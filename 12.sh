export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO; mkdir -p work && cd work
cat > go.sh <<'S'
set -ex
cd $REPO/work
gh run download 51293309115 -R Triwarr/camtux -n mac-ffmpeg-sources
python3 -m venv tools
tools/bin/pip -q install meson ninja cmake pkgconf
which pkg-config || ln -sf pkgconf tools/bin/pkg-config
export PATH="$PWD/tools/bin:$PATH"
if ! which nasm; then
 curl -fsSL --retry 3 -o nasm.tgz https://www.nasm.us/pub/nasm/releasebuilds/2.16.03/nasm-2.16.03.tar.gz
 tar xzf nasm.tgz && (cd nasm-2.16.03 && ./configure --prefix="$PWD/../tools" >/dev/null && make -s -j4 >/dev/null 2>&1; cp nasm ../tools/bin/)
fi
which nasm cmake ninja meson pkg-config
tar xzf src.tar.gz
$REPO/packaging/macos/ffmpeg.sh build src $REPO/ff
S
nohup bash go.sh > ff.log 2>&1 </dev/null &
cd $REPO
sleep 1
codesign -dv target/release/camtux 2>&1 | head -3
bash packaging/macos/bundle.sh target/release/camtux /tmp dist 2>&1 | tail -3
sleep 40; tail -5 work/ff.log
