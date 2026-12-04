//! `wormhole ssh`: host discovery from `~/.ssh/config`, custom hosts, defaults,
//! and per-box host grants.

use std::path::Path;

use crate::common::{a_record, binary, keep_box};

fn ssh_cmd(home: &Path, config: &Path, data: &Path, args: &[&str]) -> std::process::Output {
    let mut cmd = binary();
    cmd.env("HOME", home)
        .env("XDG_CONFIG_HOME", config)
        .env("XDG_DATA_HOME", data)
        .arg("ssh")
        .args(args);
    cmd.output().expect("wormhole ssh runs")
}

#[test]
fn discovers_ssh_config_hosts_and_manages_custom_and_defaults() {
    let temp = tempfile::tempdir().expect("temp dir");
    let home = temp.path().join("home");
    let config = temp.path().join("config");
    let data = temp.path().join("data");
    let ssh_dir = home.join(".ssh");
    std::fs::create_dir_all(&ssh_dir).expect("ssh dir");
    std::fs::write(
        ssh_dir.join("config"),
        "Host prod\n    HostName 185.114.48.232\n    Port 2222\n    User deploy\n",
    )
    .expect("write config");

    let list = ssh_cmd(&home, &config, &data, &["list"]);
    assert!(
        list.status.success(),
        "{}",
        String::from_utf8_lossy(&list.stderr)
    );
    let out = String::from_utf8_lossy(&list.stdout);
    assert!(out.contains("prod"), "{out}");
    assert!(out.contains("deploy@185.114.48.232:2222"), "{out}");
    assert!(out.contains("untrusted"), "{out}");

    let add = ssh_cmd(&home, &config, &data, &["add", "git@10.0.0.5:2200"]);
    assert!(
        add.status.success(),
        "{}",
        String::from_utf8_lossy(&add.stderr)
    );

    let def_on = ssh_cmd(&home, &config, &data, &["default", "prod"]);
    assert!(def_on.status.success());

    let list2 = ssh_cmd(&home, &config, &data, &["list"]);
    let out2 = String::from_utf8_lossy(&list2.stdout);
    assert!(out2.contains("10.0.0.5"), "{out2}");
    assert!(out2.contains("git@10.0.0.5:2200"), "{out2}");
    assert!(out2.contains("default"), "{out2}");

    let rem = ssh_cmd(&home, &config, &data, &["remove", "10.0.0.5"]);
    assert!(
        rem.status.success(),
        "{}",
        String::from_utf8_lossy(&rem.stderr)
    );
}

#[test]
fn grant_saves_per_box_ssh_hosts_in_host_side_record() {
    let temp = tempfile::tempdir().expect("temp dir");
    let home = temp.path().join("home");
    let config = temp.path().join("config");
    let data = temp.path().join("data");
    let ssh_dir = home.join(".ssh");
    std::fs::create_dir_all(&ssh_dir).expect("ssh dir");
    std::fs::write(
        ssh_dir.join("config"),
        "Host prod\n    HostName 185.114.48.232\n",
    )
    .expect("write config");

    let workspace = temp.path().join("proj");
    std::fs::create_dir_all(&workspace).expect("workspace");
    let id = "0123456789ab";
    keep_box(&data, &a_record(&workspace, id, None));

    let grant = ssh_cmd(&home, &config, &data, &["grant", id, "prod"]);
    assert!(
        grant.status.success(),
        "{}",
        String::from_utf8_lossy(&grant.stderr)
    );

    let record_path =
        wormhole_core::paths::record_file(&data, &wormhole_core::paths::box_key(&workspace, id));
    let record_text = std::fs::read_to_string(&record_path).expect("record");
    assert!(
        record_text.contains("ssh_hosts = [\"prod\"]"),
        "{record_text}"
    );

    let clear = ssh_cmd(&home, &config, &data, &["grant", id]);
    assert!(clear.status.success());
    let record_text2 = std::fs::read_to_string(&record_path).expect("record");
    assert!(record_text2.contains("ssh_hosts = []"), "{record_text2}");
}
