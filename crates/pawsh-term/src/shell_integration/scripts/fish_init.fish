# Pawsh automatic shell integration for Fish (loaded via XDG_DATA_DIRS vendor_conf.d)
# Emits OSC 133 (A/B/C/D), URL-encoded OSC 7 CWD, and OSC 1337 SetUserVar.
if not status is-interactive
    exit 0
end
if set -q PAWSH_SHELL_INTEGRATION
    exit 0
end

set -gx PAWSH_SHELL_INTEGRATION 1
set -g __pawsh_osc133_loaded 1
set -g __pawsh_initialized 0
set -g __pawsh_prompt_wrapped 0

function __pawsh_return_status --argument-names code
    return $code
end

function pawsh_set_user_var --argument-names key val
    if test -z "$key"
        return 0
    end
    if type -q base64
        set -l encoded (printf '%s' "$val" | command base64 2>/dev/null | string join '')
        printf '\033]1337;SetUserVar=%s=%s\007' "$key" "$encoded"
    end
end

function __pawsh_emit_osc7
    set -l encoded_pwd (string replace -a '%2F' '/' -- (string escape --style=url -- "$PWD"))
    set -l host_name "$hostname"
    if test -z "$host_name"
        set host_name localhost
    end
    printf '\033]7;file://%s%s\007' "$host_name" "$encoded_pwd"
end

function __pawsh_on_postexec --on-event fish_postexec
    set -l last_status $status
    printf '\033]133;D;%d\007' $last_status
    return $last_status
end

function __pawsh_on_preexec --on-event fish_preexec
    printf '\033]133;C\007'
end

function __pawsh_on_prompt --on-event fish_prompt
    set -l last_status $status
    if test "$__pawsh_initialized" != "1"
        set -g __pawsh_initialized 1
        printf '\033]1337;SetUserVar=pawsh_shell=ZmlzaA==\007'
        if set -q USER; and test -n "$USER"
            pawsh_set_user_var pawsh_user "$USER"
        end
        if test -n "$hostname"
            pawsh_set_user_var pawsh_host "$hostname"
        end
    end

    # Defer wrapping fish_prompt until the first prompt event so user's config.fish custom
    # fish_prompt is already defined and preserved cleanly.
    if test "$__pawsh_prompt_wrapped" != "1"; and functions -q fish_prompt; and not functions -q __pawsh_orig_fish_prompt
        set -g __pawsh_prompt_wrapped 1
        functions -c fish_prompt __pawsh_orig_fish_prompt
        function fish_prompt
            set -l __pawsh_saved_status $status
            __pawsh_return_status $__pawsh_saved_status
            __pawsh_orig_fish_prompt
            printf '\033]133;B\007'
        end
    end

    __pawsh_emit_osc7
    printf '\033]133;A\007'
    return $last_status
end
