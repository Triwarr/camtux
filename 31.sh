export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
T(){ perl -e 'alarm shift; exec @ARGV' "$@"; }
key(){ T 8 osascript -e "tell application \"System Events\" to keystroke \"$1\"${2:+ using {$2}}"; }
code(){ T 8 osascript -e "tell application \"System Events\" to key code $1${2:+ using {$2}}"; }
rec(){ (ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t $2 $OUT/$1.wav </dev/null >/dev/null 2>&1 &) ; }
procs(){ ps -axo pid,ppid,etime,command | grep -iE 'camtux|ffmpeg|ffprobe' | grep -vE 'grep|desk-server|actions-runner|/camtux/camtux/|cat \"in|in/[0-9]+\.sh' | cut -c1-150; }
cap(){ rm -f /tmp/$1.done; (T $(($2+25)) ffmpeg -v info -y -copyts -thread_queue_size 512 -f avfoundation -framerate 30 -pixel_format nv12 -i "Capture screen 0:none" -thread_queue_size 4096 -f avfoundation -i ":BlackHole 2ch" -t $2 -map 0:v -map 1:a -vf "crop=${CROP:-1440:930:240:40},scale=${W:-960}:-2" -c:v libx264 -preset ultrafast -crf 28 -c:a pcm_s16le -start_at_zero /tmp/$1.mov </dev/null >/tmp/cap.log 2>&1; touch /tmp/$1.done) & sleep 3; }
capend(){ for i in $(seq 1 80); do [ -f /tmp/$1.done ] && break; sleep 0.5; done; ls -la /tmp/$1.mov; mv /tmp/$1.mov $OUT/; rm -f /tmp/$1.done; }
mkdir -p ~/tools; cd ~/tools; cat > meas.swift <<'X'
import Foundation
import AVFoundation
import ScreenCaptureKit
import CoreMedia
// meas x y w h secs out.wav out.csv : brightness of a screen region with times, and BlackHole sound, on one clock
let a = CommandLine.arguments
let secs = Double(a[5])!
let t0 = CMTimeGetSeconds(CMClockGetTime(CMClockGetHostTimeClock()))
var csv = ""
var pcm = [Float](repeating: 0, count: Int(secs * 48000) + 96000)
var lost = 0.0; var lastEnd = -1.0
class V: NSObject, SCStreamOutput {
  func stream(_ s: SCStream, didOutputSampleBuffer b: CMSampleBuffer, of t: SCStreamOutputType) {
    guard let i = CMSampleBufferGetImageBuffer(b) else { return }
    let t = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(b)) - t0
    CVPixelBufferLockBaseAddress(i, .readOnly)
    let w = CVPixelBufferGetWidth(i), h = CVPixelBufferGetHeight(i), r = CVPixelBufferGetBytesPerRow(i)
    let p = CVPixelBufferGetBaseAddress(i)!.assumingMemoryBound(to: UInt8.self)
    var sum = 0
    for y in 0..<h { for x in 0..<w { sum += Int(p[y*r + x*4]) + Int(p[y*r + x*4+1]) + Int(p[y*r + x*4+2]) } }
    CVPixelBufferUnlockBaseAddress(i, .readOnly)
    csv += String(format: "%.4f,%.1f\n", t, Double(sum) / Double(3*w*h))
  }
}
class A: NSObject, AVCaptureAudioDataOutputSampleBufferDelegate {
  func captureOutput(_ o: AVCaptureOutput, didOutput b: CMSampleBuffer, from c: AVCaptureConnection) {
    let t = CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(b)) - t0
    let n = CMSampleBufferGetNumSamples(b)
    guard let d = CMSampleBufferGetDataBuffer(b) else { return }
    let len = CMBlockBufferGetDataLength(d); var raw = [Float](repeating: 0, count: len/4)
    CMBlockBufferCopyDataBytes(d, atOffset: 0, dataLength: len, destination: &raw)
    let ch = raw.count / max(n,1); let at = Int(t * 48000)
    if lastEnd >= 0 && t - lastEnd > 0.002 { lost += t - lastEnd }
    lastEnd = t + Double(n)/48000
    for k in 0..<n where at + k >= 0 && at + k < pcm.count { pcm[at+k] = raw[k*ch] }
  }
}
let v = V(), au = A()
let sess = AVCaptureSession()
let dev = AVCaptureDevice.DiscoverySession(deviceTypes: [.microphone, .external], mediaType: .audio, position: .unspecified).devices.first { $0.localizedName.contains("BlackHole") }!
sess.addInput(try! AVCaptureDeviceInput(device: dev))
let out = AVCaptureAudioDataOutput()
out.audioSettings = [AVFormatIDKey: kAudioFormatLinearPCM, AVLinearPCMBitDepthKey: 32, AVLinearPCMIsFloatKey: true, AVLinearPCMIsNonInterleaved: false, AVSampleRateKey: 48000, AVNumberOfChannelsKey: 2]
out.setSampleBufferDelegate(au, queue: DispatchQueue(label: "a")); sess.addOutput(out); sess.startRunning()
Task {
  let w = Int(a[3])!, h = Int(a[4])!
  if w > 0 {
    let c = try await SCShareableContent.excludingDesktopWindows(false, onScreenWindowsOnly: true)
    let cfg = SCStreamConfiguration()
    cfg.sourceRect = CGRect(x: Double(a[1])!, y: Double(a[2])!, width: Double(w), height: Double(h))
    cfg.width = 32; cfg.height = 18; cfg.minimumFrameInterval = CMTime(value: 1, timescale: 60); cfg.showsCursor = false
    cfg.pixelFormat = kCVPixelFormatType_32BGRA
    let s = SCStream(filter: SCContentFilter(display: c.displays[0], excludingWindows: []), configuration: cfg, delegate: nil)
    try s.addStreamOutput(v, type: .screen, sampleHandlerQueue: DispatchQueue(label: "v"))
    try await s.startCapture()
  }
  FileManager.default.createFile(atPath: "/tmp/meas.ready", contents: nil)
  let left = secs - (CMTimeGetSeconds(CMClockGetTime(CMClockGetHostTimeClock())) - t0)
  try await Task.sleep(nanoseconds: UInt64(max(left, 0.1) * 1e9))
  try! csv.write(toFile: a[7], atomically: true, encoding: .utf8)
  var d = Data(); let n = UInt32(Int(secs*48000)*2)
  func u32(_ x: UInt32) { withUnsafeBytes(of: x.littleEndian) { d.append(contentsOf: $0) } }
  func u16(_ x: UInt16) { withUnsafeBytes(of: x.littleEndian) { d.append(contentsOf: $0) } }
  d.append("RIFF".data(using: .ascii)!); u32(36+n); d.append("WAVEfmt ".data(using: .ascii)!); u32(16); u16(1); u16(1); u32(48000); u32(96000); u16(2); u16(16); d.append("data".data(using: .ascii)!); u32(n)
  for k in 0..<Int(secs*48000) { u16(UInt16(bitPattern: Int16(max(-1, min(1, pcm[k])) * 32767))) }
  try! d.write(to: URL(fileURLWithPath: a[6]))
  print(String(format: "gaps %.3f s", lost)); exit(0)
}
RunLoop.main.run()
X
time T 200 swiftc -O meas.swift -o meas 2>&1 | grep -E "error|real" ; ls -la meas
rm -f /tmp/meas.ready; T 30 ./meas 800 250 200 112 5 $OUT/m.wav $OUT/m.csv; wc -l $OUT/m.csv; shot perm 1
