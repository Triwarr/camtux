export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/h.sh
cat > ~/z.swift <<'E'
import CoreGraphics
import Foundation
let src = CGEventSource(stateID: .hidSystemState)
let p = CGPoint(x: 700, y: 800)
func key(_ down: Bool) { let e = CGEvent(keyboardEventSource: src, virtualKey: 55, keyDown: down)!; e.type = .flagsChanged; e.flags = down ? .maskCommand : []; e.post(tap: .cghidEventTap); usleep(100000) }
func wheel(_ dy: Int32, _ dx: Int32, _ n: Int, _ f: CGEventFlags) { for i in 0..<n { let e = CGEvent(scrollWheelEvent2Source: src, units: .pixel, wheelCount: 2, wheel1: dy, wheel2: dx, wheel3: 0)!
 e.location = p; e.flags = f; e.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1); e.setIntegerValueField(CGEventField(rawValue: 99)!, value: i == 0 ? 1 : (i == n-1 ? 4 : 2)); e.post(tap: .cghidEventTap); usleep(16000) } }
CGEvent(mouseEventSource: src, mouseType: .mouseMoved, mouseCursorPosition: p, mouseButton: .left)!.post(tap: .cghidEventTap); usleep(200000)
let m = CommandLine.arguments[1]
if m == "a" { key(true); wheel(10, 0, 10, .maskCommand); key(false) }
if m == "b" { wheel(0, -20, 10, []) }
if m == "c" { wheel(-20, 0, 10, []) }
E
swiftc -O ~/z.swift -o ~/z 2>&1 | grep error
cliclick c:549,653 w:300; k 115; shot w0 0.8
~/z a; shot w1 0.8; ~/z b; shot w2 0.8; ~/z c; shot w3 0.8; ~/z a; ~/z c; shot w4 0.8; ~/z b; shot w5 0.8
