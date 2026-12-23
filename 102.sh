export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
cat > ~/cc.swift <<'E'
import CoreGraphics
import Foundation
let a = CommandLine.arguments; let p = CGPoint(x: Double(a[1])!, y: Double(a[2])!)
let f: CGEventFlags = a[3] == "ctrl" ? .maskControl : a[3] == "cmd" ? .maskCommand : .maskShift
let kc: CGKeyCode = a[3] == "ctrl" ? 59 : a[3] == "cmd" ? 55 : 56
let s = CGEventSource(stateID: .hidSystemState)
func k(_ d: Bool){ let e = CGEvent(keyboardEventSource: s, virtualKey: kc, keyDown: d)!; e.type = .flagsChanged; e.flags = d ? f : []; e.post(tap: .cghidEventTap); usleep(80000)}
func m(_ t: CGEventType){ let e = CGEvent(mouseEventSource: s, mouseType: t, mouseCursorPosition: p, mouseButton: .left)!; e.flags = t == .mouseMoved ? [] : f; e.post(tap: .cghidEventTap); usleep(80000)}
m(.mouseMoved); k(true); m(.leftMouseDown); m(.leftMouseUp); k(false)
E
swiftc -O ~/cc.swift -o ~/cc 2>&1 | grep error
~/cc 1500 780 ctrl; shot U1 0.8; k 53; k 53
~/cc 1500 780 cmd; ~/cc 1500 713 cmd; shot U2 0.8; k 53
~/cc 1500 780 shift; ~/cc 1500 713 shift; shot U3 0.8; k 53
cliclick c:1500,780 w:200 m:460,600 w:200; ~/scr wheel 460 590 -40 0 14 none pad; shot U4 1
cliclick c:640,840 w:200 c:275,449; shot U5 1;  ~/scr wheel 460 590 -40 0 14 none pad; shot U6 1
open -a TextEdit; sleep 3; ~/cc 900 500 ctrl; shot U7 1; osascript -e 'quit app "TextEdit"'
