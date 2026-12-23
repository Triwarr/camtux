export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
pkill -x camtux; rm -rf ~/Library/Application\ Support/camtux/autosave; cp $RUNNER_TEMP/in/demo/* ~/demo/; sed -i '' "s#/tmp/demo/#$HOME/demo/#g; s/Welcome to CamTux!/Hi 😀 🎉 👍🏽/; s/sans-serif:bold/No Such Font:bold/" ~/demo/demo.camtux
open ~/demo/demo.camtux; sleep 7; cliclick c:320,430; sleep 1; cliclick c:300,523; shot f0 2
osascript -e 'tell application "System Events" to key code 53'
osascript -e 'tell application "System Events" to keystroke "e" using command down'; shot f1 2
