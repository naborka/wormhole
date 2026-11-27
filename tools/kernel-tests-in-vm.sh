#!/bin/bash
# Runs the kernel tests in a qemu VM, for a place where user namespaces are
# denied: inside a wormhole box, or any default container.
#
# Needs curl, python3, cargo. No root, no KVM. The first run fetches
# qemu, a kernel and a small rootfs (about 80 MB) into the cache. The VM
# is Alpine whatever the host: a kernel with namespaces built in, and
# BusyBox for an init.
#
#   tools/kernel-tests-in-vm.sh [test-name-prefix]
set -euo pipefail

repo=$(cd "$(dirname "$0")/.." && pwd)
filter=${1:-}
cache=${XDG_CACHE_HOME:-$HOME/.cache}/wormhole/kernel-tests-vm
qemu=$cache/qemu
kernel=$cache/kernel
rootfs=$cache/rootfs

# Bumped whenever the VM needs something new, so a cache made before it is fetched again.
version=4
if [ "$(cat "$cache/ready" 2>/dev/null)" != "$version" ]; then
  rm -rf "$cache"
  mkdir -p "$cache/apk/root" "$cache/apk-qemu" "$cache/apk-rootfs" "$qemu" "$kernel" "$rootfs"
  # Alpine's own static apk, so a host of any distro fetches the VM's
  # packages, each checked against Alpine's keys.
  alpine=https://dl-cdn.alpinelinux.org/alpine/v3.22
  curl -fsS "$alpine/main/x86_64/APKINDEX.tar.gz" | tar -xzO APKINDEX >"$cache/apk/index"
  for package in apk-tools-static alpine-keys; do
    release=$(awk -v name="$package" '/^P:/ { p = substr($0, 3) } /^V:/ && p == name { print substr($0, 3) }' "$cache/apk/index")
    curl -fsS "$alpine/main/x86_64/$package-$release.apk" | tar -xz -C "$cache/apk" 2>/dev/null
  done
  # A mirror that stalls must end the run, not hang it.
  fetch() {
    timeout 900 "$cache/apk/sbin/apk.static" --root "$cache/apk/root" --arch x86_64 \
      --repositories-file /dev/null --keys-dir "$cache/apk/etc/apk/keys" \
      -X "$alpine/main" -X "$alpine/community" --no-cache fetch "$@" >/dev/null ||
      { echo "could not fetch the VM's packages (apk fetch $*)" >&2; exit 1; }
  }
  fetch -R -o "$cache/apk-qemu" qemu-system-x86_64
  fetch -o "$cache/apk-qemu" linux-virt
  fetch -R -o "$cache/apk-rootfs" alpine-base busybox coreutils curl tar musl-utils passt \
    openssh-client-default openssh-keygen util-linux-misc
  for package in "$cache"/apk-qemu/*.apk; do
    case $package in
      *linux-virt*) tar -xzf "$package" -C "$kernel" 2>/dev/null ;;
      *) tar -xzf "$package" -C "$qemu" 2>/dev/null ;;
    esac
  done
  for package in "$cache"/apk-rootfs/*.apk; do
    tar -xzf "$package" -C "$rootfs" 2>/dev/null
  done
  chmod -R u+r "$rootfs"
  rm -rf "$cache/apk" "$cache/apk-qemu" "$cache/apk-rootfs"
  echo "$version" >"$cache/ready"
fi

work=$(mktemp -d /var/tmp/wormhole-kernel-tests.XXXXXX)
trap 'rm -rf "$work"' EXIT

cd "$repo"
cargo test -p wormhole --features kernel-tests --no-run --message-format=json 2>/dev/null >"$work/build.json"
python3 - "$work/build.json" >"$work/tests" <<'PY'
import json, sys
for line in open(sys.argv[1]):
    try:
        message = json.loads(line)
    except ValueError:
        continue
    if (message.get("reason") == "compiler-artifact" and message.get("executable")
            and message.get("profile", {}).get("test") and message["target"]["name"] == "it"):
        print(message["executable"])
PY
tests=$(cat "$work/tests")
[ -n "$tests" ] || { echo "no kernel test binary was built" >&2; exit 1; }

# The VM holds the binaries at the paths they were built for: a test
# binary carries the path of the wormhole it drives.
stage=$work/stage
cp -a "$rootfs" "$stage"
mkdir -p "$stage$repo/target/debug" "$stage$repo/crates/wormhole" "$stage/home/a" "$stage/tmp" "$stage/proc" "$stage/sys" "$stage/dev" "$stage/run" "$stage$(dirname "$tests")"
cp "$repo/target/debug/wormhole" "$stage$repo/target/debug/wormhole"
cp "$tests" "$stage$tests"
# Built on a glibc host, both need its libraries at the paths they name;
# a static build names none.
for binary in "$repo/target/debug/wormhole" "$tests"; do
  for library in $(ldd "$binary" 2>/dev/null | grep -o '/[^ ]*' || true); do
    mkdir -p "$stage$(dirname "$library")"
    cp -L "$library" "$stage$library"
  done
done
echo 'a:x:1000:1000::/home/a:/bin/sh' >>"$stage/etc/passwd"
echo 'a:x:1000:' >>"$stage/etc/group"
echo 'nameserver 10.0.2.3' >"$stage/etc/resolv.conf"
# A box's own network is a tap that pasta makes, out through a network card.
mkdir -p "$stage/mods"
for module in drivers/net/tun net/core/failover drivers/net/net_failover drivers/net/virtio_net; do
  gunzip -c "$kernel"/lib/modules/*/kernel/"$module".ko.gz >"$stage/mods/${module##*/}.ko"
done

# An initramfs cannot be pivoted out of, so the root moves to a tmpfs first.
cat >"$stage/init" <<'INIT'
#!/bin/busybox sh
/bin/busybox --install -s 2>/dev/null
mount -t proc proc /proc
mount -t devtmpfs dev /dev
mkdir -p /newroot
mount -t tmpfs -o size=3500m tmpfs /newroot
for entry in /*; do
  case "$entry" in /proc | /sys | /dev | /newroot) ;; *) cp -a "$entry" /newroot/ ;; esac
done
mkdir -p /newroot/proc /newroot/sys /newroot/dev
umount /proc
exec switch_root /newroot /init2
INIT

cat >"$stage/init2" <<INIT
#!/bin/sh
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
mkdir -p /dev/pts /dev/shm
mount -t devpts devpts /dev/pts
mount -t tmpfs -o mode=1777 tmpfs /dev/shm
mount -t tmpfs -o mode=1777 tmpfs /tmp
chmod 666 /dev/null /dev/zero /dev/full /dev/random /dev/urandom /dev/tty /dev/ptmx
for module in tun failover net_failover virtio_net; do insmod /mods/\$module.ko; done
mkdir -p /dev/net
[ -e /dev/net/tun ] || mknod /dev/net/tun c 10 200
chmod 666 /dev/net/tun
ip link set lo up
ip link set eth0 up
ip addr add 10.0.2.15/24 dev eth0
ip route add default via 10.0.2.2
hostname vm
su a -c 'cd $repo/crates/wormhole && HOME=/home/a PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin $tests kernel::$filter --test-threads=4' </dev/null
echo "kernel-tests-exit \$?"
poweroff -f
INIT
chmod +x "$stage/init" "$stage/init2"

# A cpio written by hand: the files must belong to root and to uid 1000
# in the VM, and nothing here may run as root to make them so.
python3 - "$stage" "$work/initrd.gz" <<'PY'
import gzip, os, stat, sys
root, out = sys.argv[1], sys.argv[2]

def entry(archive, name, mode, inode, data):
    owner = 1000 if name == "home/a" or name.startswith("home/a/") else 0
    fields = (inode, mode, owner, owner, 1, 0, len(data), 0, 0, 0, 0, len(name) + 1, 0)
    head = "070701" + "".join("%08X" % field for field in fields)
    archive.write(head.encode() + name.encode() + b"\0")
    archive.write(b"\0" * (-(110 + len(name) + 1) % 4))
    archive.write(data)
    archive.write(b"\0" * (-len(data) % 4))

with gzip.open(out, "wb", compresslevel=1) as archive:
    for base, dirs, files in os.walk(root):
        for name in sorted(dirs + files):
            path = os.path.join(base, name)
            info = os.lstat(path)
            if stat.S_ISLNK(info.st_mode):
                data = os.readlink(path).encode()
            elif stat.S_ISREG(info.st_mode):
                with open(path, "rb") as file:
                    data = file.read()
            elif stat.S_ISDIR(info.st_mode):
                data = b""
            else:
                continue
            entry(archive, os.path.relpath(path, root), info.st_mode, info.st_ino & 0xFFFFFFFF, data)
    entry(archive, "TRAILER!!!", 0, 0, b"")
PY

# Through its own loader: qemu is an Alpine build, and a glibc host has no musl.
timeout 1800 "$qemu/lib/ld-musl-x86_64.so.1" --library-path "$qemu/usr/lib:$qemu/lib" \
  "$qemu/usr/bin/qemu-system-x86_64" \
  -L "$qemu/usr/share/qemu" -machine q35 -cpu max -smp 4 -m 6G -nographic -no-reboot \
  -nic user,model=virtio-net-pci \
  -kernel "$kernel/boot/vmlinuz-virt" -initrd "$work/initrd.gz" \
  -append "console=ttyS0 rdinit=/init quiet panic=-1" >"$work/vm.log" 2>&1 || true

# Each failed test and everything it printed, then the summary.
awk '/^test .*FAILED/ || /^failures:/ { shown = 1 } shown || /^test result/ { print } /^test result/ { shown = 0 }' "$work/vm.log"
# `|| true`: no match must reach the check below, which shows the log.
code=$(grep -a -o 'kernel-tests-exit [0-9]*' "$work/vm.log" | tail -1 | cut -d' ' -f2 || true)
[ -n "$code" ] || { echo "the VM never finished; its log:" >&2; tail -40 "$work/vm.log" >&2; exit 1; }
# A run that ended without a test summary failed before any test did.
grep -a -q '^test result' "$work/vm.log" || { echo "no test ran; the VM's log:" >&2; tail -40 "$work/vm.log" >&2; }
exit "$code"
