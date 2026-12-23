export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; tail -3 work/ff.log | cut -c1-200; ls ff 2>/dev/null
ls -la /System/Library/Fonts/ | cut -c30- | head -60
ls "/System/Library/Fonts/Supplemental" | grep -iE "symbol|unicode|ding|sto|icon" 
