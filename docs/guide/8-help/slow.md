[User guide](../README.md) › [When something is wrong](README.md)

# It is slow, or it hangs

## It says "Getting ready to play…"

CamTux is opening your videos. Picture and sound begin together when they are ready.

While you do nothing, CamTux opens them in advance, so that **Space** plays at once. You only see this when you press it right after a jump or an edit, on a computer that needs long for it. If it stays for seconds every time, send us the log (see **Report it** below): it says what took how long.

## Playing isn't smooth

- At the top it may say **Preview copies**. CamTux is making small copies of your videos, which play much more easily. Wait until that is done.
- Close other heavy programs, and use a laptop with its charger connected: on battery many are slower.
- A lower **frame rate** in the project settings (30 instead of 60) halves the work.

The preview may leave out pictures on a slow computer. **The exported video always has all of them.**

## My recording isn't smooth

CamTux tells you after a recording when it got far fewer pictures than you asked for. Then:

- Record **An area** instead of the whole screen, or choose **30 fps**.
- On Windows, update the driver of your graphics card. CamTux uses the card for large screens.
- For a screen larger than Full HD at 60 fps, CamTux on Windows tries out what is quickest on your computer when you open the recording window. Give it up to about 15 seconds the first time.
- Set Windows' power mode to **Best performance** (Settings › System › Power). Saving power slows down the graphics chip, and with it the recording.
- Close programs that keep the computer busy.

## My recorded sound is distorted, or has holes

The computer was too busy to fetch the sound in time. The log of CamTux says "ms of sound were lost" then. What helps is the same as for a recording that isn't smooth: 30 fps, an area instead of the whole screen, the charger, and **Best performance**.

## Report it

1. Do it again, so that it is in the log: play the part that goes wrong.
2. **Help › Save log for a report…**


<img src="../images/help-menu.png" alt="The Help menu" width="470">

3. **Help › Report a problem or idea…** opens a page on GitHub. Write what you did and what happened, and drag the log onto it.

**What is in the log?** How long things took, and what kind of computer you have: processor, memory, graphics card, screens. No file names, nothing from your projects, not your name. It is a text file: read it first if you like. CamTux never sends it by itself.

If CamTux didn't close properly, it asks the next time whether you want to report that. **Don't ask again** is there, too.

---
← [Begin every video the same way](../7-export-save/templates.md) &nbsp;·&nbsp; [All topics](../README.md) &nbsp;·&nbsp; [All shortcuts](../8-help/shortcuts.md) →
