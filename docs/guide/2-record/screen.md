[User guide](../README.md) › [Record](README.md)

# Record your screen

1. Click **Record**, or press **Ctrl+R**.

<img src="../images/record-window.png" alt="The New recording window with numbers" width="432">

2. **What** (1): choose a screen, or **An area** to record only a part. How that works is under **Record a part of the screen** below.
3. Choose what else to record: your **microphone** (2), the **sound of the computer** (3), and your **camera** (4).
4. **Countdown** (5) is the time you have before it starts.
   Begin as soon as it is gone: everything is recorded from that moment on. **Esc** cancels.
5. Click **Start recording** (6).

To stop, press **Ctrl+Shift+F9** in any program (on a Mac **Shift+Cmd+2**), or click the red button in CamTux.

Each part (screen, voice, computer sound, camera) gets a track of its own, so you can change one without the others.

The files in the recordings folder begin a little earlier than what you see on the timeline: the end of the countdown is
in them. Think of that when you give such a file to someone; an export doesn't have it.

> [!NOTE]
> **Linux with Wayland:** your desktop asks which screen or window CamTux may record. The shortcut doesn't work there by itself: see [Start, pause and stop from any program](shortcut.md).

## Record a part of the screen

1. Under **What**, choose **An area**.
2. Click **Choose on the screen…**. CamTux steps aside, and shows a red frame on your screen.

<img src="../images/area.png" alt="The red frame on the screen, with the buttons below" width="700">

3. Put the frame in the right place:
   - Drag **inside** it to move it. Its size stays.
   - Drag an **edge** or a **corner** for another size.
   - Drag **beside** it to draw a new one.
4. Click **Use this area**, or press **Enter**.

You need exactly 1920 × 1080? Choose it under **Size**, or type the numbers, and then only move the frame.

## Keep your settings

Do you often record in the same way? Set everything as you like it, click **Save…** beside **Preset**, and type a name.

<img src="../images/preset.png" alt="The menu of a preset: update, rename, delete" width="560">

- Next time, choose it there. Or start at once: **Record › Start with a preset**.
- Changed something? Click **⋯**: **Update** keeps it under the same name. You can also rename or delete it there.

## Pause

Click **Pause** beside the red button, or press **Ctrl+Shift+F10** in any program (on a Mac **Option+Cmd+2**). Nothing is recorded until you click **Go on** or press it again: no picture, no sound, no keys. In the video there is no gap.

<img src="../images/paused.png" alt="The Stop and Go on buttons while a recording is paused" width="620">

## Where are my recordings?

In your Videos folder, in `CamTux/recording-` followed by the date and time. They stay there until you delete them, also when you remove them from a project.

---
← [What is where](../1-start/window.md) &nbsp;·&nbsp; [All topics](../README.md) &nbsp;·&nbsp; [Microphone, computer sound and camera](../2-record/voice-sound-camera.md) →
