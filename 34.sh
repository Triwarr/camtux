export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
T(){ perl -e 'alarm shift; exec @ARGV' "$@"; }
key(){ T 8 osascript -e "tell application \"System Events\" to keystroke \"$1\"${2:+ using {$2}}"; }
code(){ T 8 osascript -e "tell application \"System Events\" to key code $1${2:+ using {$2}}"; }
rec(){ (ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t $2 $OUT/$1.wav </dev/null >/dev/null 2>&1 &) ; }
procs(){ ps -axo pid,ppid,etime,command | grep -iE 'camtux|ffmpeg|ffprobe' | grep -vE 'grep|desk-server|actions-runner|/camtux/camtux/|cat \"in|in/[0-9]+\.sh' | cut -c1-150; }
cap(){ rm -f /tmp/$1.done; (T $(($2+25)) ffmpeg -v info -y -copyts -thread_queue_size 512 -f avfoundation -framerate 30 -pixel_format nv12 -i "Capture screen 0:none" -thread_queue_size 4096 -f avfoundation -i ":BlackHole 2ch" -t $2 -map 0:v -map 1:a -vf "crop=${CROP:-1440:930:240:40},scale=${W:-960}:-2" -c:v libx264 -preset ultrafast -crf 28 -c:a pcm_s16le -start_at_zero /tmp/$1.mov </dev/null >/tmp/cap.log 2>&1; touch /tmp/$1.done) & sleep 3; }
capend(){ for i in $(seq 1 80); do [ -f /tmp/$1.done ] && break; sleep 0.5; done; ls -la /tmp/$1.mov; mv /tmp/$1.mov $OUT/; rm -f /tmp/$1.done; }
# me name secs [x y w h] : start measuring; mee name: wait
me(){ rm -f /tmp/meas.ready /tmp/$1.mdone; (T $(($2+15)) ~/tools/meas ${3:-800} ${4:-250} ${5:-200} ${6:-112} $2 $OUT/$1.wav $OUT/$1.csv >/tmp/$1.mlog 2>&1; touch /tmp/$1.mdone) & for i in $(seq 1 40); do [ -f /tmp/meas.ready ] && break; sleep 0.25; done; }
mee(){ for i in $(seq 1 200); do [ -f /tmp/$1.mdone ] && break; sleep 0.5; done; echo "$1: $(cat /tmp/$1.mlog)"; }
cd ~/tools; python3 - <<'P'
s=open('meas.swift').read()
i=s.index('  if w > 0 {'); j=s.index('  FileManager.default.createFile')
s=s[:i]+'''  if w > 0 {
    let sc = AVCaptureScreenInput(displayID: CGMainDisplayID())!
    let H = CGDisplayBounds(CGMainDisplayID()).height
    sc.cropRect = CGRect(x: Double(a[1])!, y: H - Double(a[2])! - Double(h), width: Double(w), height: Double(h))
    sc.minFrameDuration = CMTime(value: 1, timescale: 60); sc.capturesCursor = false
    vs.addInput(sc); let vo = AVCaptureVideoDataOutput()
    vo.videoSettings = [kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_32BGRA]
    vo.setSampleBufferDelegate(v, queue: DispatchQueue(label: "v")); vs.addOutput(vo); vs.startRunning()
  }
'''+s[j:]
s=s.replace('let v = V(), au = A()','let vs = AVCaptureSession()\nlet v = V(), au = A()')
s=s.replace('class V: NSObject, SCStreamOutput {\n  func stream(_ s: SCStream, didOutputSampleBuffer b: CMSampleBuffer, of t: SCStreamOutputType) {','class V: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate {\n  func captureOutput(_ o: AVCaptureOutput, didOutput b: CMSampleBuffer, from c: AVCaptureConnection) {')
open('meas.swift','w').write(s)
P
T 150 swiftc -O meas.swift -o meas 2>&1 | grep -E "error" 
cliclick c:728,612; sleep 1; me sy 34 700 300 64 36; cliclick c:815,612; mee sy; uptime
