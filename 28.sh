export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
cd $REPO/work/ffmpeg-work/build-arm64/ffmpeg; grep -n "^EXTRALIBS=" ffbuild/config.mak
sed -i '' 's/^EXTRALIBS=.*-lc++/& -liconv/' ffbuild/config.mak
cd $REPO; git fetch -q --depth 1 origin mac-wip && git reset -q --hard FETCH_HEAD
sed 's/^build arm64/#&/; s/^rm -rf.*WORK.*//' packaging/macos/ffmpeg.sh > packaging/macos/ffmpeg2.sh; diff packaging/macos/ffmpeg.sh packaging/macos/ffmpeg2.sh
cat > work/go2.sh <<'S'
cd $REPO/work; export PATH="$PWD/tools/bin:$PATH"
(cd ffmpeg-work/build-arm64/ffmpeg && make -s -j4 ffmpeg ffprobe 2>&1 | tail -5 && strip ffmpeg ffprobe && ls -la ffmpeg)
bash $REPO/packaging/macos/ffmpeg2.sh build src $REPO/ff
echo "ff done $?"
S
nohup bash work/go2.sh > work/ff.log 2>&1 </dev/null &
sleep 50; tail -5 $REPO/work/ff.log
