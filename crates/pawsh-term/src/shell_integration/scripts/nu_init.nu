# Pawsh automatic shell integration for Nushell
# Emits OSC 133 (A/B/C/D), URL-encoded OSC 7 CWD, and OSC 1337 SetUserVar.
def pawsh_set_user_var [name: string, value: string] {
    if ($name | is-empty) { return }
    let encoded = ($value | encode base64)
    print -n $"(char esc)]1337;SetUserVar=($name)=($encoded)(char bel)"
}

if not ("PAWSH_SHELL_INTEGRATION" in $env) {
    $env.PAWSH_SHELL_INTEGRATION = "1"
    $env.__pawsh_initialized = "0"

    print -n $"(char esc)]1337;SetUserVar=pawsh_shell=bnU=(char bel)"
    let user_val = ($env.USER? | default ($env.USERNAME? | default ""))
    if not ($user_val | is-empty) {
        pawsh_set_user_var "pawsh_user" $user_val
    }
    let host_val = (try { (sys host).hostname } catch { "localhost" })
    if not ($host_val | is-empty) {
        pawsh_set_user_var "pawsh_host" $host_val
    }

    let pawsh_pre_prompt = {||
        let ec = ($env.LAST_EXIT_CODE? | default 0)
        if ($env.__pawsh_initialized? | default "0") == "1" {
            print -n $"(char esc)]133;D;($ec)(char bel)"
        } else {
            $env.__pawsh_initialized = "1"
        }
        let host_name = (try { (sys host).hostname } catch { "localhost" })
        let encoded_pwd = ($env.PWD | str replace --all "\\" "/" | url encode | str replace --all "%2F" "/")
        let leading = if ($encoded_pwd | str starts-with "/") { "" } else { "/" }
        print -n $"(char esc)]7;file://($host_name)($leading)($encoded_pwd)(char bel)(char esc)]133;A(char bel)"
    }

    let pawsh_pre_exec = {||
        print -n $"(char esc)]133;C(char bel)"
    }

    $env.config = ($env.config | upsert hooks.pre_prompt (
        ($env.config.hooks.pre_prompt? | default []) | append $pawsh_pre_prompt
    ))
    $env.config = ($env.config | upsert hooks.pre_execution (
        ($env.config.hooks.pre_execution? | default []) | append $pawsh_pre_exec
    ))

    let orig_prompt = ($env.PROMPT_COMMAND? | default {|| $"($env.PWD)> " })
    $env.PROMPT_COMMAND = {||
        let rendered = if ($orig_prompt | describe) == "closure" {
            do $orig_prompt
        } else {
            $"($orig_prompt)"
        }
        $"($rendered)(char esc)]133;B(char bel)"
    }
}
