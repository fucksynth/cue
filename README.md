# cue.

<img src="docs/icon.png" width="96" align="right" alt="cue. icon">

[ english | [русский](README-RU.md) ]

[obs](https://obsproject.com/) over your game. press **Alt + Caps Lock**, switch scenes or mute
your mic, then press it again. pin the mixer if you want to keep an eye on the levels.

![the panel with sample scenes and audio sources](docs/screen-en.png)

| | |
| --- | --- |
| ![how the panel looks](docs/view-en.png) | ![audio presets and mic filters](docs/obs-en.png) |
| ![what happens when you go live](docs/stream-en.png) | ![your own hotkeys](docs/keys-en.png) |
| ![layout](docs/editor-en.png) | ![mixer](docs/mixer-en.png) |

## how to get it

grab [cue.exe](https://github.com/fucksynth/cue/releases/latest/download/cue.exe) from
[releases](https://github.com/fucksynth/cue/releases). put it in a folder you can write to
and run it. you need 64-bit windows and obs studio.

in obs open tools → websocket server settings. turn the server on and leave authentication on.
if the panel disappears over a fullscreen game, try borderless mode.

## what it does

### the windows

click the grid next to the gear. turn on chat or the mixer and drag each window by its title.
click **pin** to keep a window visible when you hide the panel. click **done** to finish.
under **looks**, choose a scale from 80% to 130%. set **fade** to zero to skip transitions.

### twitch chat

turn on **chat**, click the login field and enter a channel name or link. press **Enter**.
a green dot and **chat connected** mean you’re in, even before the first message.
click the pencil to change channels or disconnect. you can read public chat without signing in.

![enter a twitch login](docs/chat-en.png)

### scenes and sound

right-click to pin a scene. left-click to show it on stream. click a speaker or the mic to mute it,
click again to bring it back. the slider sets the volume. the bars on the right show the level.

open the gear → **OBS** to save a mix in one of three slots. under **live** you can have
cue. bring it back when you switch scenes.

### recording and hotkeys

click the pause icon next to **stop** to pause a recording. click play to resume.
hold **stop** or **end stream** for 0.8 seconds to finish.

open **keys**, click a shortcut and press the new keys. right-click to clear it.
push-to-talk and push-to-mute work while you hold the key.

### updates

keep the name `cue.exe`. cue. checks github after 15 seconds and every six hours after that.
it verifies the version and signature before replacing the file. restart to use the new version.
you can turn this off under **looks → automatic updates**.

to go back, quit cue. from the tray, move the current exe aside and rename the
`.previous` copy to `cue.exe`.

## password and data

cue. reads the local websocket port and password from the obs config. its own settings live
in `settings.json` and `layout.json` next to the exe. quit cue. before editing either file. in `settings.json`, set `youtube_video` and `youtube_api_key` for youtube. keep the file private, the key is in plain text.

## build it yourself

[build and sign cue.](BUILD.md)
