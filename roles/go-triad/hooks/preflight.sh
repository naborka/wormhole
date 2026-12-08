#!/bin/sh
set -eu

: "${ANTHROPIC_AUTH_TOKEN:?Set ANTHROPIC_AUTH_TOKEN to a personal OpenCode Go key}"

model=deepseek-v4.1-flash

dir="$HOME/.claude"
settings="$dir/settings.json"
mkdir -p "$dir"
if [ ! -e "$settings" ]; then
    printf '{}\n' >"$settings"
fi

# Earlier three-role setup left these in kept home.
rm -f "$dir/agents/implement.md" "$dir/agents/scout.md"

tmp=$(mktemp "$dir/settings.XXXXXX")
trap 'rm -f -- "$tmp"' EXIT
jq -es --arg model "$model" '
    if length == 1 and (.[0] | type == "object") then .[0]
    else error("Claude settings must contain one JSON object") end
    | del(.modelPicker, .fallbackModel)
    | .model = $model
    | .availableModels = [$model]
    | .enforceAvailableModels = true
    | .env += {
        ANTHROPIC_DEFAULT_OPUS_MODEL: $model,
        ANTHROPIC_DEFAULT_FABLE_MODEL: $model,
        ANTHROPIC_DEFAULT_SONNET_MODEL: $model,
        ANTHROPIC_DEFAULT_HAIKU_MODEL: $model,
        CLAUDE_CODE_SUBAGENT_MODEL: $model
    }
' "$settings" >"$tmp"
mv -- "$tmp" "$settings"
trap - EXIT
