export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
. ~/tx.sh
k 53; K z; sleep 0.3; K z; sleep 0.3;K z; sleep 0.4
cliclick c:381,89 w:500 m:430,191 w:700; shot cc1 0.5; k 53; k 53
K o; shot cc2 2; K g "$C,$SH"; sleep 1; cliclick t:"$HOME/t/my test.camtux" w:900 kp:return w:1300 kp:return; shot cc3 2.5
cliclick c:275,198 w:900 dc:388,475; shot cc4 1.8
cliclick dd:520,475 w:300 dm:600,600 w:200 dm:1200,800 w:300 dm:1600,713 w:300; shot cc5 0.3; cliclick du:1600,713; shot cc6 1
K z; K z; shot cc7 1
cliclick rc:1469,1033; shot cc8 1.2; k 53
