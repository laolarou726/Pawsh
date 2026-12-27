-- Example 2: Quick Session Notes (Sandboxed Pure-Rust Lua Plugin)
--
-- Showcases:
--   - DECLARATIVE_UI: Right-drawer panel with form, badge, list, and action buttons
--   - COMMAND_PALETTE: Add, remove, list, and clear notes from Command Palette
--   - STATUS_BAR: Live note counter pill with click command
--   - SESSION_EVENTS: Tracks active session label & working directory (CWD)
--   - OVERLAY_UI: Emits subtle toast notifications on note actions

local notes = {}
local next_id = 1
local active_context = "Local Shell"

local function sync_ui()
    local list_items = {}
    for _, item in ipairs(notes) do
        table.insert(list_items, {
            id = "note-" .. tostring(item.id),
            title = item.text,
            subtitle = item.context,
            badge = "#" .. tostring(item.id),
            badge_tone = "accent",
            action_command = "ext.notes.delete",
            payload_json = json.encode({ id = item.id }),
        })
    end

    pawsh.set_status_segment({
        id = "lua_quick_notes",
        text = "Notes: " .. tostring(#notes),
        align = "right",
        tone = #notes > 0 and "accent" or "neutral",
        icon = "file-text",
        tooltip = "Quick Session Notes (" .. active_context .. ")",
        click_command = "ext.notes.list",
    })

    pawsh.set_panel({
        id = "quick_notes_drawer",
        title = "Quick Notes",
        subtitle = "Context: " .. active_context,
        placement = "right_drawer",
        nodes = {
            {
                kind = "row",
                children = {
                    { kind = "badge", label = tostring(#notes) .. " saved", tone = "accent" },
                    { kind = "button", id = "btn_clear", label = "Clear All", action_command = "ext.notes.clear", tone = "danger" },
                },
            },
            { kind = "divider" },
            {
                kind = "form",
                id = "add_note_form",
                submit_label = "Add Note",
                submit_command = "ext.notes.add",
                fields = {
                    {
                        name = "text",
                        label = "New Note",
                        kind = "text",
                        placeholder = "Jot down a command, ticket ID, or reminder...",
                        value = "",
                    },
                },
            },
            { kind = "divider" },
            {
                kind = "list",
                id = "notes_list",
                items = list_items,
                empty_text = "No notes yet. Use the form above or Command Palette to add one.",
            },
        },
    })
end

pawsh.register_command({
    id = "ext.notes.add",
    title = "Quick Notes: Add Note",
    description = "Append a new note tagged with the current session context",
    category = "External",
    handler = function(args)
        local text = ""
        if args and args.text then
            text = string.trim(tostring(args.text))
        end
        if #text == 0 then
            return { ok = false, error = "empty note" }
        end
        local entry = { id = next_id, text = text, context = active_context }
        next_id = next_id + 1
        table.insert(notes, entry)
        sync_ui()
        pawsh.emit_toast({ tone = "success", title = "Quick Notes", message = "Saved note #" .. tostring(entry.id) })
        return { ok = true, id = entry.id, count = #notes }
    end,
})

pawsh.register_command({
    id = "ext.notes.delete",
    title = "Quick Notes: Delete Note",
    description = "Remove a note by ID",
    category = "External",
    handler = function(args)
        local target_id = args and tonumber(args.id) or nil
        if not target_id then
            return { ok = false }
        end
        for idx, item in ipairs(notes) do
            if item.id == target_id then
                table.remove(notes, idx)
                sync_ui()
                return { ok = true, count = #notes }
            end
        end
        return { ok = false, count = #notes }
    end,
})

pawsh.register_command({
    id = "ext.notes.clear",
    title = "Quick Notes: Clear All",
    description = "Clear all saved quick notes",
    category = "External",
    handler = function()
        notes = {}
        sync_ui()
        pawsh.emit_toast({ tone = "accent", title = "Quick Notes", message = "Cleared all notes" })
        return { ok = true, count = 0 }
    end,
})

pawsh.register_command({
    id = "ext.notes.list",
    title = "Quick Notes: List All",
    description = "Return all saved notes as JSON",
    category = "External",
    handler = function()
        return { context = active_context, count = #notes, notes = notes }
    end,
})

pawsh.on_session_event("session_opened", function(ev)
    if ev and ev.label then
        active_context = ev.label
        sync_ui()
    end
end)

pawsh.on_session_event("cwd_changed", function(ev)
    if ev and ev.cwd then
        active_context = ev.cwd
        sync_ui()
    end
end)

pawsh.log("info", "Quick Session Notes Lua plugin ready")
sync_ui()
