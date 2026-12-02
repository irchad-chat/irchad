-- Plays a sound when someone on any of your networks starts playing
-- ELDEN RING NIGHTREIGN. Only you hear it.
--
-- Put this file and a sound (mp3, ogg, wav or flac, up to 10 s) named
-- nightreign.ogg in your scripts folder, then: /script load nightreign
local chad = require("@chad")

local GAME = "ELDEN RING NIGHTREIGN"
local SOUND = "nightreign.ogg"

-- "Playing ELDEN RING NIGHTREIGN", or "Streaming ..." while sharing it.
local function playing(activity)
  return activity ~= nil and activity:upper():find(GAME, 1, true) ~= nil
end

chad.metadata("chad/activity"):on(function(m)
  if playing(m.value) and not playing(m.old) then
    chad.print(m.target .. " is playing " .. GAME .. "!")
    chad.desktop.play(SOUND)
  end
end)
