export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
open -a CamTux; shot Y1 3; cliclick c:840,570; shot Y2 2.5
cat > ~/kb.swift <<'E'
import Carbon
let want = CommandLine.arguments[1]
let l = TISCreateInputSourceList(nil, true).takeRetainedValue() as! [TISInputSource]
for s in l { let id = Unmanaged<CFString>.fromOpaque(TISGetInputSourceProperty(s, kTISPropertyInputSourceID)).takeUnretainedValue() as String
 if id == want { print(TISEnableInputSource(s), TISSelectInputSource(s), id) } }
E
swiftc -O ~/kb.swift -o ~/kb 2>&1 | grep error
~/kb com.apple.keylayout.German; sleep 1
cliclick c:600,686 w:300
k 46; shot Y3 0.5                    # m
k 16 "$C"; shot Y4 0.7               # German Z key = undo
k 6 "$C"; shot Y5 0.7                # German Y key = redo
k 23 "$O"; shot Y6 0.7               # option+5 = [
k 22 "$O"; shot Y7 0.7               # option+6 = ]
~/kb com.apple.keylayout.Russian; sleep 1
k 6 "$C"; shot Y8 0.7                # cmd+z physical
~/kb com.apple.keylayout.US
