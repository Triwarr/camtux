export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
ps -axo pid,ppid,pgid,lstart,etime,%cpu,stat,command | grep -E "ffmpeg|camtux" | grep -v grep | cut -c1-260
for p in $(pgrep ffmpeg); do echo "== $p"; lsof -p $p 2>/dev/null | grep -E "PIPE|FIFO|CHR| [012][urw] " | head; done
ls -la ~/Library/Logs/DiagnosticReports 2>/dev/null | tail; ls -la ~/Library/Application\ Support/camtux/autosave
uptime
