export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
export LANG=en_US.UTF-8
. ~/tx.sh
printf '你好世界 日本語 한국어' | pbcopy; K v; shot A1 1.2; K a; k 51
printf 'مرحبا بالعالم שלום' | pbcopy; K v; shot A2 1.2; K a; k 51
printf 'Hi 😀👩🏽‍💻🇩🇪❤️ ✓ → ∑' | pbcopy; K v; shot A3 1.2; K a; k 51
printf 'ไทย हिन्दी Ελλ Жук' | pbcopy; K v; shot A4 1.2
K z; shot A5 0.6; K z "$C,$SH"; shot A6 0.6
K x ; K a; K x; shot A7 0.6; K v; cp "after cut/paste"
k 53; shot A8 0.6
~/scr wheel 1530 400 -40 0 20 none pad; shot A9 0.6
