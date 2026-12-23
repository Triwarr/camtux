export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; tail -2 work/ff.log | cut -c1-200
work/tools/bin/pip -q install fonttools 2>&1 | tail -1
cat > /tmp/f.py <<'P'
from fontTools.ttLib import TTFont,TTCollection
S="✦➚🎞📚◧✨⌖♫◉⏮⬆✂🗑🔊👁🔒●→🧲⚑"
for p in ["/System/Library/Fonts/SFNS.ttf","/System/Library/Fonts/Apple Symbols.ttf","/System/Library/Fonts/ZapfDingbats.ttf","/System/Library/Fonts/Supplemental/Arial Unicode.ttf","/System/Library/Fonts/LastResort.otf"]:
    f=TTFont(p); c=f.getBestCmap(); print(p,len(c),{s:c[ord(s)] for s in S if ord(s) in c}); 
    if 'fvar' in f: print([(a.axisTag,a.minValue,a.defaultValue,a.maxValue) for a in f['fvar'].axes])
P
work/tools/bin/python /tmp/f.py
