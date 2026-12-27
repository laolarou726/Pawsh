// Example 3: Environment Badge (TinyGo WebAssembly targeting Pawsh ABI v2)
//
// Build with TinyGo >= 0.32:
//   tinygo build -target=wasm-unknown -no-debug -o plugin.wasm .
//
// Demonstrates that ANY language compiling to standard WebAssembly (`wasm32`) can
// target Pawsh's `wasmi` runtime via the stable linear-memory C/WASM ABI.

package main

import (
	"strings"
	"unsafe"
)

//go:wasmimport pawsh log
func hostLog(level int32, ptr uint32, length uint32) int32

//go:wasmimport pawsh register_command
func hostRegisterCommand(ptr uint32, length uint32) int32

//go:wasmimport pawsh set_status_segment
func hostSetStatusSegment(ptr uint32, length uint32) int32

//go:wasmimport pawsh on_session_event
func hostOnSessionEvent(ptr uint32, length uint32) int32

//go:wasmimport pawsh set_declarative_panel
func hostSetDeclarativePanel(ptr uint32, length uint32) int32

//go:wasmimport pawsh write_result_json
func hostWriteResultJSON(ptr uint32, length uint32) int32

// Simple pinned allocation registry for host-owned guest buffers.
var pinnedBuffers = map[uint32][]byte{}
var currentEnv = "DEV"
var currentLabel = "Local Shell"

func strPtrLen(s string) (uint32, uint32) {
	if len(s) == 0 {
		return 0, 0
	}
	b := []byte(s)
	return uint32(uintptr(unsafe.Pointer(&b[0]))), uint32(len(b))
}

func readGuestString(ptr uint32, length uint32) string {
	if ptr == 0 || length == 0 {
		return ""
	}
	slice := unsafe.Slice((*byte)(unsafe.Pointer(uintptr(ptr))), length)
	return string(slice)
}

func classifyEnvironment(haystack string) (string, string) {
	lower := strings.ToLower(haystack)
	if strings.Contains(lower, "prod") || strings.Contains(lower, "prd") {
		return "PROD", "danger"
	}
	if strings.Contains(lower, "stag") || strings.Contains(lower, "stg") {
		return "STAGING", "warning"
	}
	return "DEV", "success"
}

func publishBadgeAndPanel(env string, tone string) {
	segJSON := `{"id":"tinygo_env_badge","text":"ENV: ` + env + `","align":"left","tone":"` + tone + `","icon":"shield","tooltip":"Active session: ` + currentLabel + `","click_command":"ext.env_badge.inspect"}`
	sp, sl := strPtrLen(segJSON)
	hostSetStatusSegment(sp, sl)

	panelJSON := `{"id":"tinygo_env_panel","title":"Environment Badge (TinyGo)","subtitle":"Detected from active session","placement":"right_drawer","nodes":[{"kind":"badge","label":"` + env + `","tone":"` + tone + `"},{"kind":"text","text":"Session: ` + currentLabel + `"},{"kind":"button","id":"btn_inspect","label":"Inspect Current Env","action_command":"ext.env_badge.inspect"}]}`
	pp, pl := strPtrLen(panelJSON)
	hostSetDeclarativePanel(pp, pl)
}

//export pawsh_plugin_abi_version
func pawshPluginAbiVersion() int32 {
	return 2
}

//export pawsh_alloc
func pawshAlloc(size int32) uint32 {
	if size <= 0 {
		return 0
	}
	buf := make([]byte, size)
	ptr := uint32(uintptr(unsafe.Pointer(&buf[0])))
	pinnedBuffers[ptr] = buf
	return ptr
}

//export pawsh_dealloc
func pawshDealloc(ptr uint32, _size int32) {
	delete(pinnedBuffers, ptr)
}

//export pawsh_init
func pawshInit() int32 {
	lp, ll := strPtrLen("TinyGo Environment Badge plugin initialized")
	hostLog(2, lp, ll)

	cmd := `{"id":"ext.env_badge.inspect","title":"Environment Badge: Inspect Active Env","description":"Return classified environment (PROD/STAGING/DEV) as JSON","category":"External"}`
	cp, cl := strPtrLen(cmd)
	hostRegisterCommand(cp, cl)

	for _, ev := range []string{"session_opened", "session_focused", "cwd_changed"} {
		sub := `{"event_name":"` + ev + `","handler":"pawsh_handle_event"}`
		ep, el := strPtrLen(sub)
		hostOnSessionEvent(ep, el)
	}

	publishBadgeAndPanel("DEV", "success")
	return 0
}

//export pawsh_handle_event
func pawshHandleEvent(ptr uint32, length uint32) int32 {
	payload := readGuestString(ptr, length)
	env, tone := classifyEnvironment(payload)
	currentEnv = env
	switch env {
	case "PROD":
		currentLabel = "Production Target"
	case "STAGING":
		currentLabel = "Staging Target"
	default:
		currentLabel = "Development Target"
	}
	publishBadgeAndPanel(env, tone)
	return 0
}

//export pawsh_command
func pawshCommand(cmdPtr uint32, cmdLen uint32, _argsPtr uint32, _argsLen uint32) int32 {
	cmd := readGuestString(cmdPtr, cmdLen)
	if cmd == "ext.env_badge.inspect" {
		res := `{"env":"` + currentEnv + `","label":"` + currentLabel + `"}`
		rp, rl := strPtrLen(res)
		hostWriteResultJSON(rp, rl)
	}
	return 0
}

//export pawsh_render_panel
func pawshRenderPanel(_ptr uint32, _len uint32) int32 {
	_, tone := classifyEnvironment(currentEnv)
	publishBadgeAndPanel(currentEnv, tone)
	return 0
}

func main() {}
