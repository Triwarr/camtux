[User guide](../README.md) › [Record](README.md)

# Start, pause and stop from any program

| System | Start and stop | Pause and go on |
|---|---|---|
| Windows, Linux with X11 | **Ctrl+Shift+F9** | **Ctrl+Shift+F10** |
| Mac | **Shift+Cmd+2** | **Option+Cmd+2** |
| Linux with Wayland | make one yourself, see below | the same |

CamTux has to be open. It may be minimised.

## Wayland

Wayland doesn't let programs have a shortcut of their own. You can make one in the settings of your desktop. On KDE Plasma:

1. Open **System Settings › Shortcuts** and add a new command.
2. As the command, enter `camtux --toggle-record`. If it isn't found: `~/.local/bin/camtux --toggle-record`.
3. Choose a key for it.
4. For pausing, make a second one with `camtux --pause-record`.

On GNOME it is in **Settings › Keyboard › View and Customise Shortcuts › Custom Shortcuts**.

---
← [Microphone, computer sound and camera](../2-record/voice-sound-camera.md) &nbsp;·&nbsp; [All topics](../README.md) &nbsp;·&nbsp; [Show the keys you press](../2-record/keys.md) →
