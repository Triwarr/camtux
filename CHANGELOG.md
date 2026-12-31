# Changelog

## 0.20.0 — 2026-12-31

**Recording: see what you record.** ([#15](https://github.com/Triwarr/camtux/issues/15), [#16](https://github.com/Triwarr/camtux/issues/16))

**New**
- **A red frame around the area you record**, and **how long you have been recording**, on the screen. Neither is in the
  video: they are next to what you record. Is there no room, because all of your only screen is recorded? On Windows the
  time is shown all the same and kept out of the video, on Linux it is in the taskbar
- **Record one window:** choose it from the list under *What*. It comes to the front when the recording begins, also out
  of the taskbar, and CamTux records the place where it is then. (On a Mac: open it from the Dock yourself)
- **How loud is my microphone?** A bar in the recording window shows it before you begin, and CamTux says so when
  nothing is heard or it is too loud. Nothing of it is kept

**Better and fixed**
- **Vertical, filled:** an upright photo fills the picture, too, like an upright video already did
- Deleting a selected part says so when a track is locked and stays as it is
- **Mac:** pasting twice quickly from the menu pastes twice. A key that is held still pastes once
- **CamTux stays out of the picture** at the beginning and the end of a recording, on a slow computer too: it waits until
  its own window is gone, and comes back after the last picture
- Part of an area lies outside the screen? What is on the screen is recorded, in that size
- The sound no longer goes on for a moment over a black picture at the end of a recording
- **Linux with X11:** after a hiccup the recorder no longer takes a burst of pictures that only cost time
- Esc while the next recording waits to begin says that there won't be one
- **Wayland:** closing a minimised CamTux never loses a number you were still typing: the question waits in the window

## 0.19.1 — 2026-12-31

**Small repairs, found by two more reviews of 0.19.**

- **Delete on a clip whose track is locked** does nothing. It used to take away what was recorded together with it
- A silenced piece of sound goes by itself with *Delete + close gap* and Ctrl+X, too
- **Freeze frame** says so when a locked track stays where it is and no longer fits the rest
- **Closing CamTux from the taskbar while it is minimised** keeps a number you were still typing, and asks
- **"Delete them now" on Windows** deletes the preview copies that were open as well. What a broken-off export or auto
  captions left behind counts and goes along
- Every folder that working files were in before is remembered until it is empty, also when its disk is away for a while
- After cancelling, *Start recording* begins as soon as the last recording is gone, but never while CamTux closes
- When only the screen stopped during the countdown, CamTux tells you, and leaves no empty track
- *No larger than … MB* looks at the longest of all the projects you export together
- The export window remembers your choices after a restart, also when you closed it without exporting
- Choosing a new key: on Wayland the shortcuts for recording wait, and on a Mac ⌘Q, ⌘W and ⌘M do, too

## 0.19.0 — 2026-12-31

**CamTux the way you want it.** Settings, your own keys and your own export presets.
([#11](https://github.com/Triwarr/camtux/issues/11), [#17](https://github.com/Triwarr/camtux/issues/17))

**New**
- **Settings**, under *File › Settings…*
- **Working files on another disk:** the smaller copies that make large videos play smoothly can take many gigabytes. Now
  you choose their folder, see how much there is, and delete them with one click
- **Your own keyboard shortcuts:** click a key, press the new one. The menus, the hints and the F1 window follow. If
  something else has that key, CamTux says so before it takes it away
- **Your own export presets:** save, change, rename and delete them. They are in one list with YouTube, Discord and
  Vertical, and work for every project
- **The ready-made ones show what they set,** and you can change it: take YouTube 1080p, make the file smaller, and save
  that under your own name. *Upright (9:16)* goes together with every other setting now
- **No larger than … MB** for an MP4, whatever limit you need, together with a height if you like, and a size like
  **720p** that is the same for every project
- Choose how often CamTux autosaves, from 5 seconds to 5 minutes

**Better**
- **Talk as soon as the countdown is gone.** Everything runs already by then, also on a computer where that takes long:
  the countdown waits for it. Before, up to 1.8 seconds could be missing; now picture and sound begin at zero,
  a quarter of a second after CamTux's window has gone. (The end of the countdown is in the files, but hidden at the
  start of the clips.) On Wayland the countdown comes after your desktop's question which screen to share
- Titles and captions stay with a **photo**, too, when you move, delete or change the order of the pictures of a slide
  show. Before, they only followed videos
- The Zoom panel says when the last zoom stays until the end of the video

**Fixed**
- The first recording changed a project size you had chosen yourself, Vertical for example
- A sound effect you click while a recording's picture is selected goes to its sound, instead of being refused
- The small pictures along the clips are made when CamTux has nothing better to do: never during a recording or an export
- If the screen can't be recorded, or you cancel during the countdown, the microphone is let go at once
- When you cut a part out and a locked track stays behind, CamTux says which one
- One damaged preset no longer takes the others with it
- **After a freeze frame** the part before it and the part after it are two: deleting one leaves the other alone
- **A picture whose sound is locked** no longer moves up without it when you delete a part and close the gap
- Alt+click on one part of a recording, then *Delete + close gap*, takes only that part. A piece of sound that you
  silenced can be deleted by itself
- **A number you are still typing** counts when you close the window, and on a Mac when you save
- **Vertical, filled:** the small picture of your camera stays in view. *All of the picture* blurs the bars of 4:3 videos, too
- An effect for a clip on a locked track isn't given to another clip of that recording instead
- The export window remembers your choices, also when you close it without exporting. *Only the selected range* switches
  itself off when there is no range any more
- Holding Ctrl+R (or Ctrl+S, Ctrl+E…) does it once, not again and again. The same goes for **Ctrl+Shift+F9** on Linux:
  held a little long to stop a recording, it could start a new one
- A cancelled recording is gone at once, also when you close CamTux right after

## 0.18.0 — 2026-12-30

**Many clips at once, and a lot that first-time users tripped over.** Two people who had never seen CamTux made a video
with it, and a lead programmer read the code. Nearly everything they ran into is fixed here.

**New**
- **Drop a clip where two others meet**, and they make room. So clips change places by dragging
- **Several clips at once:** drag a box around them, or use Ctrl+click, Shift+click or Ctrl+A. Then move, split, copy,
  delete, colour or group them (Ctrl+G) together. Shift+drag pushes everything that comes after along, on every track
- **Effects as tiles:** 18 colour styles, 6 frames and 6 sound effects, to drag onto a clip or to click
- **Small pictures along the whole clip**, so every piece shows what is in it
- **Auto captions with one button.** No more commands to type: *Get auto captions* downloads what is needed, once
- **Fill** and **Blur the bars** on the picture itself, as long as a clip leaves black bars
- **Aim an arrow** by dragging its two ends
- **Close this gap** when you right-click one, and a button *Delete + close gap*
- Zoom has its own place on the left, and shapes are higher up in Annotate

**Better**
- A size you chose yourself (Vertical, say) stays when the first clip arrives
- Long titles go on in a new line instead of running off the picture
- A recording is deleted, copied and duplicated as one piece, picture and sound (Alt+click picks only one)
- **Captions, arrows, zooms and markers belong to the lowest video under them** and stay at their moment of it, when
  you move, push, delete or change the order of clips. If captions can't come along, CamTux says so
- A zoom no longer goes on in the next recording
- **The first word is kept:** a recording waits for the microphone to wake up before the picture begins
- Changing size or place in Properties does the same as dragging, also on a clip with animations
- Messages appear where you see them, and Undo says what was undone
- The volume slider has 100 % in the middle, a double click puts a clip behind the last one, "Start recording" always
  stays in view, and a right-click in a selected range is about that range
- Cursor effects go to all selected recordings
- **Mac:** CamTux can be signed with a certificate of its own, so macOS keeps your permissions after an update

**Fixed**
- Cutting could leave an invisible sliver of a clip, which pushed its neighbour to another track after reopening
- If an ffmpeg that was started in advance fails, the ordinary way takes over
- **Jumping in a video could take 20 seconds** when that video had been slow to open once. CamTux read through
  everything up to the new place; now it starts there ([#4](https://github.com/Triwarr/camtux/issues/4))
- On a slow computer, a recording with click sounds made the whole mix start the slow way
- An autosave or export that fails now gives the real reason, also in the log (without names of files). The log says for
  each video how it was opened and how long its first picture took
- A file that couldn't be looked into for a moment was remembered as an ordinary one: an HDR video could stay grey
- **Mac:** Esc in "Choose on the screen…" leaves the area as it was, and an area that only gets an even size isn't
  reported as moved to another screen

## 0.17.5 — 2026-12-30

**For computers where everything takes long to start.** A tester's log showed it: on his laptop every start of ffmpeg
took about 5 seconds, on his desktop next to nothing. ([#4](https://github.com/Triwarr/camtux/issues/4),
[#7](https://github.com/Triwarr/camtux/issues/7), [#12](https://github.com/Triwarr/camtux/issues/12))

- **Space on such a computer:** CamTux now measures how long ffmpeg takes to start. Where that is long, it keeps a few
  of them waiting with everything loaded, and only tells them which file. On a computer that we made just as slow,
  playing began after 5.2 seconds before, and mostly within 0.1 to 1.8 now. Pressed many times in a row it can still
  take longer once
- **"Choose on the screen…" on Windows** takes its picture of the screens itself, without starting ffmpeg for each
- **Automatic captions:** choose the language that is spoken. When Whisper guessed wrong, everything came out in English
- **Mac:** an area that lies on two screens is moved onto one before it is recorded, and CamTux says so. It used to be
  cut off without a word
- When an autosave fails (a full disk), CamTux tells you
- When an export breaks off, the message says why, and at which moment

## 0.17.4 — 2026-12-26

**The Boxing Day patch: fixes a crash on Windows. Please update.** Our penguin ate too much, sat on the "Choose on the
screen" button, and CamTux fell over. He has apologised.
([#9](https://github.com/Triwarr/camtux/issues/9), [#10](https://github.com/Triwarr/camtux/issues/10),
[#4](https://github.com/Triwarr/camtux/issues/4), [#8](https://github.com/Triwarr/camtux/issues/8))

- **Draw your frame, keep your app.** "Choose on the screen…" ended CamTux on Windows. It opens now, in front of
  everything, and Esc and Enter work. Should a graphics driver ever refuse something, CamTux says so and goes on. From
  now on no version leaves the igloo before this has been tried on a real Windows
- **Space means now.** Press Space and it plays. CamTux opens your videos and sound while you are still thinking, so
  "Getting ready to play…" has much less to do. The log now says what took how long
- **Fewer holes in the sound.** On a very busy computer the sound recorder now goes first, and it knows from the sound
  card's own clock what is missing instead of guessing. On overloaded Windows test machines 4 of 5 recordings had holes
  before, and 5 of 10 now: better, not perfect. If sound was lost, the log says how much, so send it to us
- **Everybody starts together.** Sound used to turn up a moment after the picture on the timeline, like that one friend.
  Both begin at the same moment now (the bit that was left out is still in the clip: drag its left edge to get it back)
- **Laptops can breathe.** With up to 8 threads, anything above full HD at 40 pictures a second is encoded by the
  graphics card, so the processor has time for the rest
- When the graphics do end CamTux, the log now says why

## 0.17.3 — 2026-12-25

**Quicker recording of large screens on Windows, again.** ([#8](https://github.com/Triwarr/camtux/issues/8))

- Taking a picture of the screen, converting its colours and encoding it now happen at the same time instead of one
  after the other. Before, they waited for each other, so pictures were lost while the processor had nothing to do
- The screen is looked at twice as often as needed, so that a picture that comes a little late isn't missed
- Intel's encoder uses its own circuit in the chip, which leaves the rest to the desktop
- CamTux tries out more ways on your screen and takes the quickest whose colours are right. If you start recording
  before it is done, it takes the best one so far
- When none of them keeps up, the log says how quick each step is by itself
- CamTux now tells you when a recording got less than 92% of the pictures that you asked for (it was 85%)

## 0.17.2 — 2026-12-24

**Signed updates.** Each release is now signed with a key that only CamTux's maker has. From this version on, CamTux
only installs an update when that signature is right, so nobody else can slip one in, not even someone who gets into
the releases page.

- The signatures are of the new kind of minisign 2, which is meant to withstand quantum computers as well. To check a
  download yourself: `minisign -V -p assets/update.pub -m SHA256SUMS.txt -x SHA256SUMS.txt.minisig`

## 0.17.1 — 2026-12-24

**Quicker recording of 4K screens on Windows with Intel or AMD graphics.** ([#8](https://github.com/Triwarr/camtux/issues/8))

- Pictures of a large screen now stay on the graphics card, from the screen to the encoder. Fetching each one into the
  computer's memory and converting its colours there held a 4K screen at 60 down to about 48 pictures a second
- Graphics cards and their drivers differ, so CamTux first tries out both ways on your screen: whether the colours are
  right, and how many pictures a second each makes. It takes the better one. That happens once, takes a few seconds,
  and is in the log
- CamTux now tells you when a recording got less than 85% of the pictures that you asked for (it was 70%)
- On all systems: pausing a recording within its first three seconds no longer makes the rest of it go the slow way

## 0.17.0 — 2026-12-24

**Smooth recording of 4K screens, recording presets, and a frame you can move.**
([#6](https://github.com/Triwarr/camtux/issues/6), [#7](https://github.com/Triwarr/camtux/issues/7),
[#8](https://github.com/Triwarr/camtux/issues/8))

Large screens at 60 pictures a second
- **Windows**: the screen is taken over from the graphics card (desktop duplication) instead of being copied by the
  processor, which reached only about 16 pictures a second on a 4K screen. Where that doesn't work, for example over
  a remote desktop, and for several screens at once, it goes the old way
- **All systems**: above Full HD at 60 the graphics card encodes the recording if it can. Otherwise the processor
  does, with a quicker setting on computers that need it
- **Linux with Wayland**: the colours of the picture are converted by several processor cores. One alone couldn't keep
  up with a 4K screen at 60
- If far fewer pictures were recorded than you asked for, CamTux says so afterwards, and the log has the numbers

Recording window
- **Presets**: keep all recording settings under a name; update, rename and delete them. *Record › Start with a preset*
  begins at once
- **The area**: drag inside the frame to move it and keep its size, drag its edges for another size, or drag beside it
  to draw a new one. *Size* has the usual ones
- **Choose on the screen…** shows the frame on your screens in their real size

## 0.16.0 — 2026-12-24

**Pause a recording, export in one click, and show the keys you press.**

Recording
- **Pause and go on**: the *Pause* button beside *Stop*, `Ctrl+Shift+F10` in any program (`Option+Command+2` on a
  Mac), or `camtux --pause-record`. Picture, sound, camera, pointer and shortcuts all stop, and afterwards each is
  one file without a gap
- **Keyboard shortcuts in the picture**: tick *Show keyboard shortcuts* in the recording window, and what you press
  comes as keycaps on a track of its own. Only shortcuts and keys such as F5 and Esc are noted, never what you type,
  and nothing at all in a pause. By hand: *Annotate › Keys*

Export
- **Ready-made**: YouTube 1080p and 4K, Discord under 10 or 25 MB, and Vertical 9:16 for Shorts, Reels and TikTok,
  where you choose which part of the picture fills the screen
- **With the graphics card**: NVIDIA NVENC, VAAPI, Intel Quick Sync, AMD AMF and Apple VideoToolbox. Choose *Auto*,
  *Hardware* or *Software*. Each is tried out first, and if one fails on the way the processor makes the video
- The pictures are drawn by several processor cores at a time, which is most of the work
- **A queue**: add exports while others are being made, also of other projects, or a file for each part between the
  markers

Texts and projects
- **Styles**: keep the font, colours, padding and corners of a text under a name, give them to others, or to every
  new one
- **Templates**: *File › Save as template* keeps your intro, outro, logo and music. The next recording goes in between
- CamTux warns before it saves over a project that was changed on the disk in the meantime: overwrite it, save yours
  under another name, or reload
- It also warns when a project is already open in another window

Fixed
- A project with a text of more than 20,000 bytes could become impossible to open if it was cut in the middle of a
  letter like é. Texts that are too long are now cut between letters, and CamTux says so

Updates
- Updates can be signed: once the project's key is in place, CamTux only installs what was signed with it

## 0.15.0 — 2026-12-24

**Import always works on Linux, and a tidier window.**

Files
- On a Linux desktop without a file window for programs (no desktop portal, no `zenity`), *Import* and the
  other buttons that choose a file did nothing. CamTux now opens a file window of its own there, and says what
  to install to get your desktop's. The question before replacing a file works there too
- With `zenity`, its window has a title that says what it is for

Panels
- Panels with more than fits show a scrollbar
- *Properties* begins at the top when you select another clip
- The **?** marks open the guide beside themselves instead of on top of what you were looking at. The one in the
  first question can be clicked as well
- The names of the tools on the left are larger and brighter
- *Media* and *Properties* show just the name of a file; its folder is in the tooltip
- *Help › Look for updates* says why when it has to wait, for example during a recording

Timeline
- Callouts, captions and library items added near the end of the video end with it, instead of making the project
  longer
- One time instead of three: under the preview
- The playhead's handle hangs below the times, so you can read them
- The name of a clip has a solid background, and is beside its thumbnail on low tracks

## 0.14.0 — 2026-12-24

**Quicker and steadier** ([#2](https://github.com/Triwarr/camtux/issues/2),
[#3](https://github.com/Triwarr/camtux/issues/3), [#4](https://github.com/Triwarr/camtux/issues/4)).

Playback and speed
- The sound card leads the clock that picture, text and playhead go by, so they can't drift apart, however
  long you play
- Drawing the window takes about a third of the time in a long project: waveforms are prepared once, for
  every zoom level
- After a recording its files are finished and read at the same time instead of one after the other. On a busy
  computer it is on the timeline in about half the time
- Making preview copies stops while something plays, and otherwise has the lowest priority on Windows
- When a picture takes a moment, the canvas says so instead of staying black

Timeline
- *Split* and *Delete* are at the timeline now
- Markers have a row of their own, so their names don't cover the times
- A clip's name has a strip of its own, above its picture and waveform

Window
- All tools on the left fit without scrolling in most windows
- *Undo* and *Redo* are easier to see, and grey when there is nothing to undo or redo

## 0.13.0 — 2026-12-24

**The user guide is in CamTux**: *Help › User guide*. With all its pictures, a search box, and without
internet. It is always about the version you have.

**A small ? in every panel** opens the page about that panel. CamTux asks once whether you want them.
*Help › Enable tutorial* switches them on or off at any time, and updates leave your choice alone.

## 0.12.0 — 2026-12-24

**Playback on a computer that is slow, busy or hot** ([#3](https://github.com/Triwarr/camtux/issues/3),
[#4](https://github.com/Triwarr/camtux/issues/4)). Pressing the space bar could do nothing for 20 seconds
or more, and what played then was completely out of step.

**A whole project in one file** ([#5](https://github.com/Triwarr/camtux/issues/5)): *File › Save a copy
with all media*.

**A user guide**, with questions and answers first and then how to do things, step by step, with pictures:
*Help › User guide*.

Playback
- Pressing play never makes the window stand still. When it takes a moment, CamTux says so
- Playback starts when picture and sound are both ready, however long that takes. Before, it started
  after 6 seconds without them, and never caught up
- When a video on the way takes long to open, everything waits for it together: picture, sound, text
  and boxes stay in step
- The next clips are opened earlier on a computer where opening them takes longer

Projects
- *Save a copy with all media* makes one `.camtux` file with the project and every video, sound and
  picture in it: as a backup, or to take to another computer. Opening it unpacks it into a folder of
  its own. It is a zip file inside, so 7-Zip and the like can look into it
- An ordinary project file stays small: it only holds what you did, not the media
- A zip file with a project and its media in it can be opened, too

Smaller things
- Esc closes the project settings
- The Cursor panel no longer runs out of its side

Help and reports
- *User guide* and *Report a problem or idea* did nothing on some Linux desktops. CamTux now tries
  every way to open your browser, and if there is none it gives you the address
- *Save log for a report*: how long things took and what kind of computer it is. No file names and
  nothing from your projects, and it is only sent if you send it
- When CamTux didn't close properly, it offers to report that the next time. "Don't ask again" is there, too

## 0.11.0 — 2026-12-23

**Picture, text and sound in step** ([#4](https://github.com/Triwarr/camtux/issues/4)). The whole
program was gone over again, by using it: on Linux and on Windows, with a test that listens to
what comes out of the sound card.

**CamTux for the Mac** (beta): recording, editing and exporting on macOS 14.2 or newer, on Apple
silicon and Intel, with photos from an iPhone (HEIC), too. It is new, so please report what doesn't
work.

**The changelog in CamTux**: the update window has a button for it, and so has the Help menu. It
shows what changed in every version.

Playback
- Picture and sound start together, when both are ready, and go by one clock. Before, the clock
  ran while the video and sound were still being opened: a black start, no sound at first, and
  text and boxes that came late
- On Windows sound goes straight to the sound card instead of through a helper program: it is
  there at once and doesn't fall silent. It moves along when headphones are plugged in or out
- Going over cuts, into fast clips and through transitions no longer stalls, and a transition
  over a cut no longer turns the picture black for seconds
- An edit during playback is seen and heard at once, without a gap in the sound
- The last picture stays at the end, instead of a black flash
- Colour LUTs and shadows play more than twice as quickly; a slow computer leaves out pictures
  instead of falling behind
- HDR videos (from phones) have their colours in the preview and in exports

Recording
- **Ctrl+Shift+F9** starts and stops a recording in any program (Windows and X11; Shift+Command+2
  on a Mac)
- Choose which screen to record. Screen, sound and camera arrive as one piece on the timeline and
  stay together when you cut or move them (right-click › Unlink takes them apart)
- Linux: a sound recorder of its own. System sound is where it was heard, also when nothing
  played at first; another default output or microphone is followed, and one that is unplugged
  isn't silently replaced by something else
- Choose an area on a picture of the screen
- A microphone that stops is shown next to Stop at once, and is picked up again within seconds when
  it comes back
- Long recordings stay in step to the end; the computer doesn't fall asleep; a full disk is
  noticed in time
- A recorder that breaks off is started again, and after a crash the recording is offered at the
  next start, up to its last second
- The microphone, camera and other choices are remembered

Editing
- What was recorded together is split, moved and sped up together, and smart focus zooms go along
- Transitions are easy to see on the timeline; missing files are shown there and in the picture
- A frame can be frozen with everything in it, removing a used file asks first, and a part cut
  out with Ctrl+X can be pasted
- Numbers: a double-click selects the whole number, Esc leaves the old one
- Fonts are chosen from a list of what is on the computer
- Text wraps, right-to-left scripts, Asian scripts and emoji are shown properly
- Drag transitions onto a clip's start or end, and library items to where you want them
- Files that were moved or renamed are found again, or pointed out with Locate…
- Deleting, splitting and moving never touch locked tracks; Esc calls off a drag; undo covers
  typing step by step; volume points, zooms and animation arrows can be deleted with Del
- Captions import with any encoding, also WebVTT; auto captions find the language by themselves
- Changing the canvas size and back leaves everything where it was
- Nothing is cut off in the panels any more, and windows open in the middle

Export
- Slowed-down clips keep their sound, and normalised exports are exactly as long as the timeline
- The window can be moved, shows the time that is left and remembers your choices
- GIFs keep pure white white
- Sound with one channel is heard at its full strength (it was 3 dB quieter)
- Works with hundreds of clips. Colours are tagged so players show the right ones. Volume counts
  after noise removal and levelling
- The finished file is shown selected in its folder
- Closing CamTux during an export asks first; cancelling leaves no half file; an export onto a
  file that is open elsewhere goes next to it

Windows
- Needs no Visual C++ runtime. Uses Direct3D 12 first. The installer waits for a CamTux that is
  open, and starting CamTux again brings up the one that is running
- Several files at once can be opened with CamTux
- If CamTux ever closes by itself, `crash.log` says why

Help
- A new Help menu: a shortcuts window with keys you can read at a glance, the guide, reporting a
  problem, updates, and About

Tidiness
- Nothing goes on running when CamTux has closed, however it closed. With ffmpeg 8.1 a helper
  could stay behind and keep a processor busy
- The icons look the same on every system

## 0.10.1 — 2026-12-22

**CamTux keeps itself up to date.**
- At startup CamTux looks on GitHub for a newer release and, if there is one, shows what's
  new and offers to update. You choose: Update, Later or Skip this version
- Help > Download the latest version does the same whenever you want, and
  Help > Look for updates at startup switches the startup check off
- Updating downloads the package that matches how CamTux was installed (Windows installer or
  portable folder, Linux AppImage or user install), checks it against the release's
  checksums, puts it in place and restarts after asking about unsaved work
- `camtux --update` does it from a terminal

## 0.10.0 — 2026-12-22

**A much quicker editor** ([#3](https://github.com/Triwarr/camtux/issues/3)) and no more
seeming freeze after a recording ([#2](https://github.com/Triwarr/camtux/issues/2)).
- Preview copies: CamTux makes a small copy of each video in the background, with a key
  frame every few frames, and the preview uses it for jumping and playback. When the
  playhead rests, the picture is drawn again from the original at full quality. Exports
  always use the originals. The copies live in the cache folder (at most 10 GB, unused
  ones go after 30 days)
- Playback through zooms and scale animations no longer restarts the video decoder for
  every frame; playback goes over cuts without stopping
- Playback draws smaller pictures when the computer can't keep up, instead of stuttering
- Ctrl+wheel (and pinching) zooms the timeline: it did nothing
- The window no longer redraws all the time while nothing changes
- Starting and stopping sound, looking for microphones and cameras, and freeze frame no
  longer hold up the window
- After a recording: the window comes back at once and says what it's doing; the clip is on
  the timeline before its waveform is ready; with ffmpeg 7.1+ (included on Windows) the
  recording is finished in place instead of being copied
- Recordings have a key frame every second, so other editors jump around in them quicker too

## 0.9.1 — 2026-12-21

- Licence changed from MIT to the **GNU General Public License v3 or later**
  (`LICENSE`, `Cargo.toml`, the Windows installer and exe details, README).
  Releases up to 0.9.0 stay available under MIT.
- README: Open Source Alternatives badge in the footer.

## 0.9.0 — 2026-12-21

**CamTux runs on Windows**, and every release now comes as ready-made packages.
- Windows 10/11 port:
  - screen recording of all screens or an area (ffmpeg gdigrab), with a cursor log for
    cursor effects and click sounds
  - microphone and system audio through WASAPI (system audio is loopback of any output,
    silence included so it stays in sync), webcam through DirectShow
  - preview sound through ffplay; fonts found by name (fontconfig-style names such as
    "sans-serif:bold" work on both systems); the `--toggle-record` shortcut; the app icon
    in the exe; no console windows for the helper programs
- Release packages, built and checked by GitHub Actions for every release:
  - Linux: `camtux-VERSION-linux-x86_64.tar.gz` (with `install.sh`, also `--system`
    and `--uninstall`) and a portable `CamTux-VERSION-x86_64.AppImage`
  - Windows: `CamTux-VERSION-windows-x64-setup.exe` (per-user installer, Start menu,
    optional desktop shortcut and .camtux association) and a portable
    `CamTux-VERSION-windows-x64-portable.zip`; both include FFmpeg
- `camtux --version`
- Checksums for downloads are computed by CamTux itself (no `sha256sum` needed)
- CI builds and tests on Windows too

## 0.8.3 — 2026-12-21

- New project page: the logo, highlights, a screenshot gallery (editor, transitions,
  library, annotations, behaviors, audio, recording, export) and an up-to-date feature
  list

## 0.8.2 — 2026-12-21

**Fixes from re-reviews #11 and #12 of 0.8.1 (#1)**. Every finding is fixed, each with a
test that fails on 0.8.1.
- H1: projects saved by 0.7.4 with an Overshoot or Elastic arrow cut mid-way load on
  their original curve again (0.8.1's validation clamped their `norm`, turning a scale
  of 3.18 into −12.4). On load such arrows are converted to the exact `from` form, a
  `norm` is only corrected when it doesn't belong to its arrow, and cutting them again
  stays on the curve. Tested with Back, Elastic, Bounce and InOut, cut at 2, 5 and 7.5 s,
  through save, load and a second cut
- Stopping playback (or opening another project) drops the click windows it queued that
  no worker has started, and windows playback passes while it waits are dropped too.
  Background encoders run under `nice` (#11)
- M1: Auto captions mixes without click sounds and no longer touches the preview's
  build queue
- M2: with the window minimised or hidden (eframe then runs only `logic`), the click
  wait follows the playback clock: no missed restarts, and no rewinding to where the
  window was hidden. Tested by driving `App::logic` alone
- M3: answering the unsaved-changes question while a recording runs or imports closes
  through the window's close path (finish, import, ask again). Recording can't start
  while a question is open, and Recover waits for the recording too. Tested on the app
  and checked in it
- L1: when a cursor log's press list becomes ready, the restart happens right away, so a
  later clip's windows are queued long before playback reaches it
- L2: a window request reports its own state (ready / building / failed) and the graph
  uses it as is, so a window finishing in between can't be lost
- L3: a failed window is reported once and retried during playback once its retry is
  due; the "Preparing click sounds…" status clears when nothing is being prepared
- L4: ffprobe, frame grabs and waveform decodes have time limits (30 s / 30 s /
  10 min), so a stalled reader can't keep an import, or the recording guard, busy
  forever
- Tests that build the app use a private state folder; two export tests no longer rely
  on another test having created their output folder, and the two click-failure tests
  take turns (forgetting failures is process-wide); both only failed on CI

**New app icon**: the penguin icon is used for the window, the taskbar, the app menu and
the logo at the left of CamTux's own menu bar.
`install.sh` installs it at 64–1024 px and removes the old drawn icon.

## 0.8.1 — 2026-12-20

**Fixes from re-review #10 of 0.8.0 (#1)**
- C1: pressing Play no longer starts an ffmpeg for every click window to the end of the
  project.
  - Preview windows go to one shared queue, built by two workers. The newest playback's
    windows come first, in the order it reaches them, so seeking and playing moves the
    new position to the front.
  - The preview restarts only when the window it is about to reach (or is in) becomes
    ready; that restart picks up every window ready by then.
  - Exports still build their windows in order on the export thread.
  - Tests: a 4-hour recording with a click every 30 s. No more than two encoders at
    once, the first window ready while the last is still queued, a seek jumping the
    queue, all 48 windows built. Plus the restart rules
- C2: an import job that panics now still sends a result (an error the user sees), so a
  crashed reader can't leave New/Open disabled or block quitting. The same guard covers
  thumbnail and waveform jobs. Checked in the app with a crashing import: the error
  shows, File › New is enabled, and Quit goes on to the save prompt

## 0.8.0 — 2026-12-20

**Fixes from re-reviews #8 and #9 of 0.7.4 (#1)**. Everything is fixed, including the
part of M2 that 0.7.4 left open.
- M2b: a split, cut or trimmed clip with a start→end move now plays exactly the part of
  the whole clip's curve it covers (clips remember the span of the original ease), so
  the motion no longer stalls at the cut or drifts off its path. The test compares 200
  points across every piece of a double split, `cut_range` (with and without ripple),
  head and tail trims, and trimming back out
- Arrows cut mid-way remember the state they started from and continue on their exact
  curve, with no division by what's left of the ease. Bounce and elastic arrows cut
  where they touch their end value keep their wobble. Tested for every ease at 100+ cut
  points, cut twice. Projects cut by 0.7.4 are converted on the next cut
- An arrow that runs past a clip's end is no longer squeezed into what's left (which
  sped it up at every cut); it's cut off at the end like the footage
- Hand-edited `phase`, `norm` and move spans are tamed when a project opens
- Click sounds are built in fixed 5-minute windows of the recording's own timeline:
  - every media file sharing a cursor log (e.g. `screen.mp4` and `screen.mov`) gets
    all its clicks, and a window always has the same length, so a seek inside it
    always has audio (A1, and no way back to the H2 hang)
  - a preview or export only builds the windows it plays, not the whole recording (B3)
  - the press list is read off the UI thread; until it's ready the preview waits for
    it like for a window being built (B4)
  - a window that failed is tried again after a minute, and when a project is opened
    (note 2)
  - old cached click tracks are removed
- Click sounds at the edge of a window or clip are no longer clipped (every mixer input
  is padded to full length), and a click-only export is exactly as long as the project
  (the mix is cut by sample count)
- Quitting or switching projects waits until the recording's files are in the project
  (A2); checked in the app with a slowed-down import
- Cursor logs in the old form are cleaned up like current ones, and a project whose
  cursor log is too big says so when it opens; an import shows it in a dialog instead
  of the status bar (B1)
- Stopping playback forgets the click sounds it was waiting for, and a narration take
  never reports or waits for click sounds (B2)
- The autosave lock test tolerates a child process briefly holding the lock (B5)
- Two more tests made robust under heavy parallelism: the click-retry test checks only
  its own builds, and the first-sample test no longer assumes ffmpeg starts quickly

## 0.7.4 — 2026-12-20

**Fixes from re-review #7 of 0.7.2 @ 628aeb3 (#1)** — every high, medium and low fixed
- H1: a multiline Speech callout (tall, narrow box) no longer panics the compositor; the
  tail's clamp bounds stay ordered for every box shape and tail position (regression
  test covers every callout style × tail × tall text)
- H2: an export whose first piece has no clicks no longer hangs ffmpeg. A clip only
  gets a click input when it has presses in its range, the output is capped at the
  project length, and click tracks are now FLAC in Matroska, which ffmpeg can seek
  (a raw FLAC piped from the builder had no seek table, so `-ss` into it read silence).
  New test: click-only export with an empty first piece finishes and has the click
- M1: click-track builds are bounded by the recording's length (max 24 h), and cursor
  logs are sanitised on load (finite, in-range, sorted samples; sane cursor images)
- M2: split, cut and trims continue a clip's start→end move instead of replaying it:
  each piece goes from where the whole clip was at its start to where it was at its end
- M3: cutting through animation arrows keeps every arrow that crosses the cut (also
  ones still waiting behind another) and continues each on its original curve from
  where it was, including eased ones (arrows remember their phase)
- M4: File › Quit goes through the window's close path, so a running recording is
  finished and imported first; New, Open and Open recent are disabled while recording
- M5: pasting finds the copied clip's media by file path (adding it to the project if
  needed), so a clip copied from another project never picks up the wrong footage;
  a clip whose file is gone isn't pasted
- M6: a click track becoming ready no longer restarts playback during a narration take
- L1: Library Replace works for names with characters that get sanitised
- L2: the text raster cache is capped at 128 MB, not just by count
- L3: freeze frame at a clip's very start or end no longer overlaps clips
- L4: switching projects clears the editable-cursor cache and the selected arrow
- L5: click sounds follow the clip's audio: muted clips and muted tracks are silent,
  hidden tracks keep their clicks like their audio
- L6: the cursor logger caps its size (lower sample rate after ~4 h of motion, a hard
  stop well under the reader's limit, bounded cursor images), writes the log
  atomically, and importing a recording whose log is too big says so
- L7: the `.cube` LUT cache keeps at most 8 LUTs
- Rust 1.100 clippy: `as_chunks` instead of `chunks_exact`, one range loop rewritten
- CI: GitHub Actions runs clippy (warnings are errors) and the tests on current stable

## 0.7.3 — 2026-12-20

**Fixes from re-review #7 (#1)**
- R1: a click track that can't be built (a recording without mouse clicks, an
  unwritable cache folder, ffmpeg failing) no longer makes preview playback restart
  over and over. Every track's outcome is remembered (ready, building, failed, no
  clicks); failed and empty ones are never rebuilt in a loop, and a failure is shown
  once ("Click sounds unavailable: …")
- R2: when click sounds become ready, playback restarts in the same mode, so Play
  selection still stops at the selection's end
- The preview only waits for (and restarts for) the click tracks its own audio asked
  for; a build for another recording no longer restarts the current preview

## 0.7.2 — 2026-12-19

**Fixes from re-review #6 (#1)** — every note and nit fixed
- Smart focus only replaces the zooms it made itself (zoom keys now remember whether
  they were generated); zooms you placed by hand stay. Older projects' keys count as
  hand-placed
- Editable cursor: the cursor image is also refreshed every second and whenever the
  pointer moves onto another window, so it keeps up even on X servers that don't send
  cursor-change events
- Moving the cursor log onto the video's clock writes a temporary file and renames it,
  and leaves the log untouched if it can't be read or written — it's the only copy of
  the cursor in editable-cursor recordings
- While click sounds are still being prepared the status bar says "Preparing click
  sounds…", and preview audio restarts by itself when they're ready, so the first play
  already has them
- `pactl` runs with `LC_ALL=C.UTF-8` (untranslated labels, UTF-8 device names kept),
  falling back to `C` where that locale doesn't exist
- Tests no longer change process-wide environment variables (per-thread overrides for
  the click and autosave folders); an unused test render was removed

## 0.7.1 — 2026-12-19

**Fixes from re-review #5 (#1)** — every finding fixed
- H1: click sounds no longer render a full-length WAV per play position. Each recording
  gets one mono FLAC click track on its own timeline (an hour with clicks: under 4 MB,
  built in seconds, streamed through the encoder with no big buffer), trimmed and timed
  like the clip's audio. The UI never waits for it: a missing track is built in the
  background (exports build it right away). Cached per cursor log and volume, unused
  tracks pruned after 30 days; the test uses its own cache folder
- M1: the editable cursor and click effects line up with the picture — the cursor log
  is moved onto the video's clock (the screen recorder's measured first frame). A
  recording whose cursor lives only in its log now says so on load if the log is missing
- M2: dropping a project onto the window asks to save unsaved changes first
- M3: microphone, system-audio and narration device lists work on non-English systems
  (`pactl` is read with `LC_ALL=C`)
- M4: Library assets are checked like opened projects: at most 64 layers, sizes and
  arrows clamped, overlapping clips moved, untrusted file limits; saving over an existing
  asset asks first and writes atomically
- L1: trimming a clip's start keeps animation arrows on the same moment of the footage
  (an arrow cut mid-way keeps its state); trimming the end shortens or drops arrows past
  it; live trims rebase from the clip as it was when the drag began
- L2: narration is placed where the microphone's first sample really landed
- L3: letter-by-letter + typewriter count the same characters (spaces included)
- L4: emoji bitmaps are capped at 1024 px (smooth scaling above) and both the emoji and
  letter caches are bounded by memory, not just count
- L5: cursor logs are size-capped and parsed once (shared cache); the recorder only fetches
  cursor images when the cursor changes (XFixes cursor events); emoji thumbnails are drawn
  on a background thread; smart focus replaces its earlier zooms inside the clip; projects
  that use emoji say so when the emoji pack isn't installed

## 0.7.0 — 2026-12-19

**Callout shapes**
- Text can sit in a speech bubble, thought cloud, burst, banner, arrow tag, ribbon,
  oval, sticky note, pill or box; speech and thought tails point anywhere, and every
  shape takes an outline colour and width. Ten ready-to-use presets with previews in
  Annotate; clicking one with a text selected re-shapes that text

**Emoji**
- The full emoji set (about 1,600 plus skin tones) from Microsoft's open-source Fluent
  Emoji (MIT licence), glossy colour style, drawn as vectors (sharp at any size)
- Emoji browser in Annotate: groups, search by name or emoji, skin-tone picker
- Downloaded once (≈24 MB, pinned version, SHA-256 checked) by `install.sh` or from the
  app; CamTux itself ships no emoji artwork

**Behaviors, animations, cursor**
- Letter-by-letter behaviors for text, with an adjustable delay between letters
- Animation arrows can be dragged on the timeline: the dot moves the start, the
  arrowhead the end, the line the whole animation
- Click sounds: a short synthesised click at every recorded mouse click, in the preview
  and the export, with its own volume

## 0.6.0 — 2026-12-19

Five new sections in the left rail, all written from scratch for CamTux.

**Library**
- 19 ready-made, animated assets in 7 groups: titles (title card, bold, light, quote),
  lower thirds (classic, pill, right-side), chapters (chapter, step label), calls to
  action (button, like & share, social handle), callouts (click here, highlight + label,
  headline banner), intros & outros (3-2-1 countdown, end card) and backdrops
- Live preview tiles; double-click or "Add at playhead" puts the asset on free tracks
- Save any selected clip to your own library and reuse it in any project

**Behaviors**
- 18 presets (pop up, fade, fly in, shift, drift, pulse, wiggle, jump & fall, explode,
  reveal, spin, float, heartbeat, swing, shake, blink, unfold, dream)
- Each has an In, a During (looping) and an Out stage; change any stage's style, timing,
  loop time and intensity. Works on text, shapes, images and video
- A badge on the clip shows its behavior

**Animations**
- Animation arrows on clips: scale up/down, scale to fit, tilt left/right, fade in/out,
  move left/right/up/down, restore and custom, with 7 easing curves
- Edit each arrow's start, length, easing and end values; dragging the clip on the
  canvas after an arrow changes where that arrow ends
- Smart focus: zooms in automatically wherever the cursor settles in a screen recording

**Cursor Effects**
- Highlight, glow, spotlight (dims the rest) and a magnifying lens that follows the cursor
- Left- and right-click effects: rings, ripple, burst, target, dot
- New "Editable cursor" recording option (X11): the cursor is logged with its real
  images instead of being burnt into the video, so you can resize, hide, shadow and
  smooth it afterwards
- Cursor logs now record clicks; older recordings keep working

**Voice Narration**
- Record your voice while the timeline plays; the recording goes on its own Narration
  track at the right time. Optionally mutes the timeline (no echo without headphones)

## 0.5.0 — 2026-12-18

**Drag and drop from the desktop**
- Drag files from your file manager onto CamTux: drop on the Media panel to add them to
  Media, or on the timeline to add them at the end of the timeline. Both areas light up
  while you drag. A dropped `.camtux` project opens.
- Works on Wayland too: winit (under eframe) has no Wayland drag-and-drop, so CamTux
  listens on the Wayland data device itself (`src/wayland_dnd.rs`). Tested with a real
  drag in a headless sway session; `CAMTUX_DND_DEBUG=1` prints the events
- Files that are already in Media are reused instead of imported twice

**System audio**
- The record dialog has a "System audio" choice: Off, Default output, or any output
  device. It records to its own track, separate from the microphone
- Works without `pactl` (falls back to PulseAudio/PipeWire's default monitor) and says
  so if system audio can't be started instead of skipping it silently

## 0.4.2 — 2026-12-18

**Fixes from re-review #4 (#1)**
- T7: colour dips (fade through black/white, flash, light burn, TV switch, snapshot)
  now tint the clip's own pixels instead of painting a box over its whole area, so
  transparent text padding, shapes, crops, rounded corners, keyed-out areas and PNG
  alpha stay see-through; new test `dips_keep_transparency`
- N1: reading a waveform cache marks it as used, so the 90-day prune only removes
  caches that really went unused
- N2: the mask-intersection code is its own function (`reveal_mask`) with a direct test

## 0.4.1 — 2026-12-18

**Fixes from re-review #3 (#1)**
- T1: fade through black/white, flash, light burn, TV switch and snapshot now only tint
  the clip they're on, not the whole frame; audio clips get no picture transitions
  (the panel explains to use fade in/out instead)
- T2: leaving iris shapes (heart, star, triangle) keep their orientation; only wipes
  and other directional reveals continue in the partner's direction
- T3: an in and an out transition that overlap now both apply (the masks intersect);
  when trims or speed changes make them longer than the clip they share it
- T4: Strobe flashes at most 3 times a second; flashing transitions carry a
  photosensitivity note in their tooltip
- T5/T6: the preview cards are drawn in memory (no PNG cache, no ffmpeg, no first-open
  hitch); RGB split reuses its buffer; the "every transition" test now also fails a
  transition that changes nothing; new tests for dips, exit shapes and overlapping reveals
- O1: the UI no longer deep-copies the project every frame; it compares in place and
  clones only after a change
- O2: the waveform cache uses a fixed FNV-1a hash; old cache files and ones unused for
  90 days are removed at start-up

## 0.4.0 — 2026-12-18

**89 transitions with live previews**
- Eight groups: fade & dip (fade through black/white, flash, blur dissolve, ghost,
  light burn), slide & whip (whip pans with motion blur, drop, rise, swap, card swipe,
  elastic), zoom & spin (zoom in/out, pop, zoom blur, spin, twirl, zoom spin, spiral,
  roll, bounce, stretch, squeeze, TV switch), 3D & flip (flips, card flip, four cubes,
  door, swing, fold), wipes (hard and gradient wipes, diagonal, barn doors, clock, fan),
  shapes (circle grow/close, box, diamond, star, heart, plus, triangle, circle sides,
  diamond spin), patterns (blinds, checkerboard, stripes, pixel dissolve, hex blocks,
  diamonds, dots, zipper, mosaic, rain) and stylized (glitch, RGB split, pixelate,
  pixel storm, snapshot, shake, strobe, static noise, VHS)
- Transitions panel: search, category filter, preview tiles rendered by CamTux's own
  compositor (hover to play, click to pick, double-click to apply to both ends)
- Works on video, images, text and shapes; the preview and the export use the same code
- Older projects open unchanged

**Fixes from re-review #2 (#1)**
- L1: stray autosave lock files are cleaned up; each session removes its own files on exit
- L2: long volume envelopes become a balanced expression tree (~30x faster to evaluate)
- L3: the orphan autosave stays locked while the recover prompt is open
- L4: the autosave test uses its own directory (`CAMTUX_STATE_DIR`)
- L5: opening a project lists anything it had to repair (overlaps moved, missing media dropped)
- L6: clippy is clean (all targets)
- Older items: one reused mask buffer instead of a full-frame allocation per masked clip,
  imports run on two worker threads instead of one thread each, and "Export frame as PNG"
  renders in the background
- Whisper model download is pinned to a fixed revision and checked with SHA-256

## 0.3.0 — 2026-12-18

**New look ("Midnight" theme)**
- Branded header with grouped actions, icon tool rail, uppercase section headings
- Desktop UI font (Inter / Cantarell / Noto / Fira when installed), layered dark palette, teal accent
- Canvas with soft shadow, pill transport bar, timeline with coloured track tags,
  rounded gradient clips, label pills, icon toggles and a playhead handle

**Fixes from the re-review (#1)**
- N1: autosaves are named per session and owned through a file lock, so PID reuse can't hide or delete them
- N2: closing during a recording waits until the recording is on the timeline
- N3: only known media file types are read (no playlists / ffconcat)
- N4: envelopes keep up to 8000 points exactly; beyond that the least important points go first
- N5: preview filter-graph files are cleaned up
- N6: clips with missing media are dropped, `src_in` is kept inside the media; unsafe paths stay visible but are never read
- N7: recorded streams are aligned by when their first sample arrived (from ffmpeg progress reports), not by process start; screen/webcam encode with zero-latency so the measurement isn't skewed
- N8: saving keeps symlinks and permissions and syncs the directory
- `peaks()` no longer leaves a zombie on read errors; portal token saved 0600
- End-to-end tests generate their own media with ffmpeg test sources

## 0.2.0 — 2026-12-18

A full recording, video and audio editing suite.

**Audio editor**
- Volume points (envelope) on the waveform, "duck here", auto-duck music under speech
- Remove silences automatically; silence or play a selected range
- Clip speed 10–1600 % with pitch kept; compressor, bass/treble, mono, noise removal, levelling
- Level meter; export to MP3, M4A, OGG, FLAC and WAV with optional loudness normalisation

**Video**
- Colour controls, filter presets, lift/gamma/gain colour wheels, .cube LUTs, video scopes
- Crop, rounded corners, border, drop shadow, green-screen removal, blurred background fill
- Start/end animation (Ken Burns), typewriter text, Pop transition, freeze frame
- Export to MP4, WebM and GIF at 100/75/50/25 % size, or a single frame as PNG

**Workflow**
- Markers with YouTube chapters, captions with SRT import/export, auto captions via Whisper
- Copy/paste, ripple delete, J/K/L, snapping toggle, autosave with crash recovery, recent projects
- X11 custom recording area

**Fixes from the code review (#1)**
- No panics on narrow projects or very short clips
- Closing during a recording finishes and saves it; recordings are crash-safe
- Projects and LUTs are validated on load; ffmpeg only reads local files
- Safe, atomic export and save; hardened `--toggle-record` socket; verified model download

## 0.1.0 — 2026-12-18

First version: screen, microphone, system audio and webcam recording; multi-track
timeline; annotations, transitions, zoom-n-pan; MP4 and MP3 export.
