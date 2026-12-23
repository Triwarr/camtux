[User guide](../README.md) › [Record](README.md)

# Start and stop from any program

| System | Shortcut |
|---|---|
| Windows, Linux with X11 | **Ctrl+Shift+F9** |
| Mac | **Shift+Cmd+2** |
| Linux with Wayland | make one yourself, see below |

CamTux has to be open. It may be minimised.

## Wayland

Wayland doesn't let programs have a shortcut of their own. You can make one in the settings of your desktop. On KDE Plasma:

1. Open **System Settings › Shortcuts** and add a new command.
2. As the command, enter `camtux --toggle-record`. If it isn't found: `~/.local/bin/camtux --toggle-record`.
3. Choose a key for it.

On GNOME it is in **Settings › Keyboard › View and Customise Shortcuts › Custom Shortcuts**.

---
← [Microphone, computer sound and camera](../2-record/voice-sound-camera.md) &nbsp;·&nbsp; [All topics](../README.md) &nbsp;·&nbsp; [Record a voice-over](../2-record/narration.md) →
