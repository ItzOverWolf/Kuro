-- Kuro helper script for mpv (loaded with --script by the Kuro app).
--
--   Ctrl+P  picture-in-picture: small, borderless, always on top, bottom-right corner
--   Ctrl+D  switch Sub <-> Dub on dual-audio files
--
-- Sub = Japanese audio + full English subtitles. Dub = English audio + signs & songs only.
-- Kuro passes the starting mode as --script-opts=kuro-dub=yes|no; it is applied to every
-- episode in the playlist, and Ctrl+D changes it for the rest of the session.
--
-- Releases often leave language tags empty and name tracks "Eng", "Jap" or "Signs",
-- and the default subtitle track is often signs-only, so this does not rely on mpv's
-- --alang/--slang matching alone.
--
-- Both actions are also script messages ("kuro-pip", "kuro-dub-toggle"),
-- so an OSC like uosc can put them on buttons.
--
-- With kuro-embedded=yes mpv is drawing inside Kuro's window (--wid): it can't move or
-- resize that window, so picture-in-picture is handed to Kuro with
-- "script-message kuro-app pip", and fullscreen is done by Kuro watching mpv's
-- fullscreen property. Kuro shows its own control bar under the video, so mpv's
-- on-screen controller only appears in fullscreen, where that bar is hidden.

local mp = require 'mp'
local options = require 'mp.options'

local opts = { dub = false, embedded = false }
options.read_options(opts, 'kuro')

local JAPANESE = { ja = true, jp = true, jpn = true, jap = true, japanese = true }
local ENGLISH = { en = true, eng = true, enm = true, english = true, ['en-us'] = true, ['en-gb'] = true, dub = true }

-- Track language and title, lower-cased and split into words.
local function has_word(track, set)
    local text = ((track.lang or '') .. ' ' .. (track.title or '')):lower()
    for w in text:gmatch('[%a%-]+') do
        if set[w] then return true end
    end
    return false
end

local function is_japanese(t) return has_word(t, JAPANESE) end
local function is_dub_track(t) return t ~= nil and has_word(t, ENGLISH) and not is_japanese(t) end

local function is_signs(t)
    local title = (t.title or ''):lower()
    return t.forced or title:find('sign') ~= nil or title:find('song') ~= nil
end

-- English, or untagged and not marked Japanese (other languages are skipped).
local function english_sub(t)
    local lang = (t.lang or ''):lower()
    return has_word(t, ENGLISH) or ((lang == '' or lang == 'und') and not is_japanese(t))
end

local function tracks_of(kind)
    local out = {}
    for _, t in ipairs(mp.get_property_native('track-list') or {}) do
        if t.type == kind then out[#out + 1] = t end
    end
    return out
end

local function first(list, pred)
    for _, t in ipairs(list) do
        if pred(t) then return t end
    end
end

local function current_audio(audios)
    local id = mp.get_property_number('aid')
    return first(audios, function(t) return t.id == id end)
end

-- Sub / Dub --------------------------------------------------------------------

-- Select audio and subtitles for Sub or Dub. Returns false when the file has no
-- audio for that mode; the current audio is kept and subtitles follow it.
local function apply(dub)
    local audios = tracks_of('audio')
    local audio, found = audios[1], true
    if #audios > 1 then
        audio = first(audios, dub and is_dub_track or is_japanese)
        if audio then
            mp.set_property_number('aid', audio.id)
        else
            found = false
            audio = current_audio(audios)
        end
    end

    local subs = tracks_of('sub')
    local sub
    if is_dub_track(audio) then
        sub = first(subs, function(t) return english_sub(t) and is_signs(t) end)
    else
        sub = first(subs, function(t) return english_sub(t) and not is_signs(t) end)
            or first(subs, english_sub)
    end
    if sub then
        mp.set_property_number('sid', sub.id)
    elseif is_dub_track(audio) then
        mp.set_property('sid', 'no')
    end
    return found
end

local function toggle_dub()
    local audios = tracks_of('audio')
    if #audios < 2 then
        mp.osd_message('This file has only one audio track')
        return
    end
    local want_dub = not is_dub_track(current_audio(audios))
    if apply(want_dub) then
        opts.dub = want_dub
        mp.osd_message(want_dub and 'Dub' or 'Sub')
    else
        mp.osd_message(want_dub and 'No English audio in this file' or 'No Japanese audio in this file')
    end
end

mp.register_event('file-loaded', function()
    if not apply(opts.dub) then
        mp.osd_message(opts.dub and 'No English audio in this episode' or 'No Japanese audio in this episode', 3)
    end
end)

-- Picture-in-picture ---------------------------------------------------------

local pip = false
local saved = {}

local function toggle_pip()
    if not pip then
        saved.fullscreen = mp.get_property_native('fullscreen')
        saved.border = mp.get_property_native('border')
        saved.geometry = mp.get_property('geometry') or ''
        saved.scale = mp.get_property_number('current-window-scale')
        mp.set_property_native('fullscreen', false)
        mp.set_property_native('border', false)
        mp.set_property_native('ontop', true)
        -- 28% of the screen wide, 24px from the right edge, 64px above the bottom.
        mp.set_property('geometry', '28%-24-64')
        pip = true
        mp.osd_message('Picture-in-picture')
    else
        mp.set_property_native('ontop', false)
        mp.set_property_native('border', saved.border ~= false)
        mp.set_property('geometry', saved.geometry or '')
        if saved.fullscreen then
            mp.set_property_native('fullscreen', true)
        elseif saved.scale then
            mp.set_property_number('window-scale', saved.scale)
        end
        pip = false
    end
end

if opts.embedded then
    toggle_pip = function() mp.commandv('script-message', 'kuro-app', 'pip') end
    mp.observe_property('fullscreen', 'bool', function(_, fs)
        mp.commandv('script-message', 'osc-visibility', fs and 'auto' or 'never', 'no_osd')
    end)
end

mp.add_key_binding('ctrl+p', 'kuro-pip', toggle_pip)
mp.add_key_binding('ctrl+d', 'kuro-dub-toggle', toggle_dub)
mp.register_script_message('kuro-pip', toggle_pip)
mp.register_script_message('kuro-dub-toggle', toggle_dub)
