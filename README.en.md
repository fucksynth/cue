# cue.

[download cue.exe](https://github.com/fucksynth/cue/releases/latest/download/cue.exe) · [русский](README.md)

control OBS over your game. press **Alt + Caps Lock** to show or hide the preview, scenes, audio mixer and stream controls.

## get started

1. install OBS Studio on Windows x64. open Tools → WebSocket Server Settings. enable the server and keep password authentication on.
2. save cue.exe in a writable folder and run it. cue. tries to launch OBS from the default install location.
3. click a microphone icon to mute or unmute. scene buttons switch the program feed immediately. hold the stream or record button for 0.8 seconds to stop. a short click during recording toggles pause.

## settings

open the gear → looks to choose the display, accent, scale or language. profiles and presets live under OBS. in keys, click a shortcut to change it or right-click to clear it.

cue. reads the local WebSocket settings from OBS. keep settings.json next to the app private. it can contain your YouTube key. exclusive fullscreen may hide the overlay.

## updates

keep the filename cue.exe. cue. checks GitHub Releases 15 seconds after launch and every 6 hours. it verifies the version and ECDSA P-256 signature before replacement. restart to use the new version. to roll back, exit and rename the .previous backup to cue.exe. turn off checks under looks → automatic updates.

[build and release](BUILD.md)
