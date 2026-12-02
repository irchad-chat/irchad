-- An IrChad script. Copy it to <data dir>/scripts/ and type /script load example.
-- Linux: ~/.local/share/irchad/scripts/, Windows: %APPDATA%\IrChad\data\scripts\
local chad = require("@chad")

local seen = 0

-- /hello [name] says hello in the buffer you typed it in.
chad.command("hello", function(args, cx)
  chad.send(cx.network, cx.target, "hello " .. (args ~= "" and args or "world"))
end)

-- Called for each new message from someone else.
chad.on("message", function(m)
  seen += 1
  if m.text:lower():find("ping") then
    chad.print(m.nick .. " said ping in " .. m.target)
  end
end)

-- Only the desktop app has panels.
if chad.has("desktop") then
  chad.desktop.panel("Example", function(ui)
    ui:heading("Example script")
    ui:label(seen .. " messages seen")
    ui:separator()
    if ui:button("Reset") then
      seen = 0
    end
  end)
end
