export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
ls -la ~/Library/Logs/DiagnosticReports | tail -4
f=$(ls -t ~/Library/Logs/DiagnosticReports/camtux* | head -1)
python3 - "$f" <<'P'
import json,sys
t=open(sys.argv[1]).read().split('\n',1); d=json.loads(t[1])
print(d.get('exception'),d.get('termination'),d.get('asi'))
th=[x for x in d['threads'] if x.get('triggered')][0]
for fr in th['frames'][:40]: print(d['usedImages'][fr['imageIndex']].get('name'),fr.get('symbol','')[:110])
P
ps -axo pid,ppid,etime,%cpu,command | grep -E "ffmpeg|camtux" | grep -v grep | cut -c1-160
# repeat with unsaved work and the Open dialog
osascript -e 'tell application "System Events" to keystroke "m"'; sleep 0.5
K i; shot J1 1.5; K q; shot J2 2.5
