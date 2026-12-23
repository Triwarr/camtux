export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
mv ~/Library/Application\ Support/camtux ~/camtux-config-old; mkdir -p ~/old; mv ~/Movies/CamTux ~/old/Movies-CamTux; ls ~/camtux-config-old
cliclick dc:481,155; shot txt 4
osascript -e 'tell application "TextEdit" to quit'
cliclick c:500,400 w:300 dc:313,155; shot q1 5
shot q2 5
ps ax | grep -i camtux | grep -v grep
