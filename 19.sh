export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
mkdir -p ~/clips; cd ~/clips; ffmpeg -version | head -3
F="drawbox=t=fill:color=white:enable='lt(mod(t,1),0.1)'"
A="aevalsrc='0.5*sin(2*PI*1000*t)*lt(mod(t,1),0.1)':s=48000:d=30"
T="drawtext=text='%{pts\:hms}':fontsize=80:fontcolor=red:x=50:y=50"
G(){ ffmpeg -v error -y -f lavfi -i "color=black:s=$1:r=30:d=30,$F" -f lavfi -i "$A" "${@:3}" $2 && echo ok $2; }
time G 1280x720 sync.mp4 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac -b:a 128k
time G 1920x1080 hevc.mp4 -c:v libx265 -preset ultrafast -tag:v hvc1 -pix_fmt yuv420p -c:a aac 2>/dev/null
time G 1280x720 prores.mov -c:v prores_ks -profile:v 2 -c:a pcm_s16le
time G 3840x2160 uhd.mp4 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac
time ffmpeg -v error -y -f lavfi -i "testsrc2=s=1920x1080:r=30:d=10" -c:v libx265 -preset ultrafast -pix_fmt yuv420p10le -color_primaries bt2020 -color_trc smpte2084 -colorspace bt2020nc -x265-params "colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc" -tag:v hvc1 hdr.mp4 2>/dev/null
time ffmpeg -v error -y -i sync.mp4 -vf "select='if(lt(mod(t,4),2),1,not(mod(n,3)))'" -fps_mode vfr -c:v libx264 -preset ultrafast -c:a copy vfr.mp4
ffmpeg -encoders 2>/dev/null | grep -E '264|265|prores|vp|toolbox'; ls -la
shot dock
