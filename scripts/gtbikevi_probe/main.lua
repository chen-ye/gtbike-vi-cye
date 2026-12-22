-- Phase 0 quick probe for VODKA + ViceHook (ViceLua 5.4).
-- Drop into <vodka-mods>\scripts\gtbikevi_probe\main.lua
-- F11: spawn Endurex Aerobike (tribike) and mount
-- F12: toggle 30 km/h forward speed test

local TRIBIKE = 0xC6886898E7AAE4AF
local test_speed = 0.0
local smoothed_grade = 0.0

local function spawn_bike()
  local me = vh.native("PLAYER::PLAYER_PED_ID")
  local pos = vh.native("ENTITY::GET_ENTITY_COORDS", me, false)
  local hdg = vh.native("ENTITY::GET_ENTITY_HEADING", me)
  local veh = vh.spawn_vehicle(TRIBIKE, pos, hdg)
  if veh then
    vh.native("PED::SET_PED_INTO_VEHICLE", me, veh, -1)
    vh.native("PED::SET_PED_CAN_BE_KNOCKED_OFF_VEHICLE", me, 1)
    vh.native("ENTITY::SET_ENTITY_INVINCIBLE", me, true)
    vh.notify("GTBikeVI probe: spawned tribike")
  else
    vh.notify("GTBikeVI probe: spawn failed (see ViceHook.log)")
  end
end

vh.hotkey("F11", spawn_bike)
vh.hotkey("F12", function()
  test_speed = (test_speed > 0.0) and 0.0 or 8.33
  vh.notify(string.format("GTBikeVI probe: test speed %.1f km/h", test_speed * 3.6))
end)

vh.on_frame(function()
  local me = vh.native("PLAYER::PLAYER_PED_ID")
  local veh = vh.native("PED::GET_VEHICLE_PED_IS_USING", me, false)
  local spd = 0.0
  local on_veh = veh ~= nil
  if on_veh then
    local fwd = vh.native("ENTITY::GET_ENTITY_FORWARD_VECTOR", veh)
    if fwd then
      local horiz = math.max(0.01, math.sqrt(fwd.x * fwd.x + fwd.y * fwd.y))
      local raw_grade = (fwd.z / horiz) * 100.0
      if math.abs(raw_grade) <= 40.0 then
        smoothed_grade = smoothed_grade * 0.96 + raw_grade * 0.04
      end
    end
    spd = vh.native("ENTITY::GET_ENTITY_SPEED", veh) or 0.0
    if test_speed > 0.0 then
      vh.native("VEHICLE::SET_VEHICLE_FORWARD_SPEED", veh, test_speed, false)
    end
  end
  vh.draw.rect(0.75, 0.02, 0.23, 0.075, 0x101418CC)
  vh.draw.text(
    string.format("SPD %.1f km/h | GRADE %+.1f%%", spd * 3.6, smoothed_grade),
    0.76,
    0.036,
    0.019,
    0xFFFFFFFF,
    0,
    2
  )
  vh.draw.text("F11 Bike | F12 30km/h", 0.76, 0.064, 0.014, 0x94A3B8FF, 0, 3)
end)
