export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
T(){ perl -e 'alarm shift; exec @ARGV' "$@"; }
key(){ local u=""; [ -n "$2" ] && u=" using {$2}"; T 8 osascript -e "tell application \"System Events\" to keystroke \"$1\"$u"; }
code(){ local u=""; [ -n "$2" ] && u=" using {$2}"; T 8 osascript -e "tell application \"System Events\" to key code $1$u"; }
rec(){ (ffmpeg -v error -y -f avfoundation -i ":BlackHole 2ch" -t $2 $OUT/$1.wav </dev/null >/dev/null 2>&1 &) ; }
procs(){ ps -axo pid,ppid,etime,command | grep -iE 'camtux|ffmpeg|ffprobe' | grep -vE 'grep|desk-server|actions-runner|/camtux/camtux/|cat \"in|in/[0-9]+\.sh' | cut -c1-150; }
cap(){ rm -f /tmp/$1.done; (T $(($2+25)) ffmpeg -v info -y -copyts -thread_queue_size 512 -f avfoundation -framerate 30 -pixel_format nv12 -i "Capture screen 0:none" -thread_queue_size 4096 -f avfoundation -i ":BlackHole 2ch" -t $2 -map 0:v -map 1:a -vf "crop=${CROP:-1440:930:240:40},scale=${W:-960}:-2" -c:v libx264 -preset ultrafast -crf 28 -c:a pcm_s16le -start_at_zero /tmp/$1.mov </dev/null >/tmp/cap.log 2>&1; touch /tmp/$1.done) & sleep 3; }
capend(){ for i in $(seq 1 80); do [ -f /tmp/$1.done ] && break; sleep 0.5; done; ls -la /tmp/$1.mov; mv /tmp/$1.mov $OUT/; rm -f /tmp/$1.done; }
# me name secs [x y w h] : start measuring; mee name: wait
me(){ rm -f /tmp/meas.ready /tmp/$1.mdone; (T $(($2+15)) ~/tools/meas ${3:-800} ${4:-250} ${5:-200} ${6:-112} $2 $OUT/$1.wav $OUT/$1.csv >/tmp/$1.mlog 2>&1; touch /tmp/$1.mdone) & for i in $(seq 1 40); do [ -f /tmp/meas.ready ] && break; sleep 0.25; done; }
mee(){ for i in $(seq 1 200); do [ -f /tmp/$1.mdone ] && break; sleep 0.5; done; echo "$1: $(cat /tmp/$1.mlog)"; }
qn(){ T 6 osascript -e 'tell application "CamTux" to quit' >/dev/null 2>&1; sleep 1.2; cliclick c:906,555; for i in $(seq 1 20); do pgrep -x camtux >/dev/null || break; sleep 0.5; done; sleep 1; procs; }
pgrep -x camtux; codesign -dvv /Applications/CamTux.app 2>&1 | grep -E "flags|Authority|Signature"
mkdir -p ~/tools; cd ~/tools; cat > fake.m <<'X'
#import <AppKit/AppKit.h>
#import <objc/runtime.h>
// test aid: this VM's panel service hangs; answer file panels from /tmp/panel.txt (paths, one per line; empty: cancel)
@interface FakePanel : NSObject
@property BOOL isOpen;
@end
static NSArray *paths(void) { NSString *s = [NSString stringWithContentsOfFile:@"/tmp/panel.txt" encoding:4 error:nil] ?: @"";
  NSMutableArray *a = [NSMutableArray new]; for (NSString *l in [s componentsSeparatedByString:@"\n"]) if (l.length) [a addObject:[NSURL fileURLWithPath:l]]; return a; }
static void note(NSString *s) { NSFileHandle *f = [NSFileHandle fileHandleForWritingAtPath:@"/tmp/panel.log"]; [f seekToEndOfFile]; [f writeData:[[s stringByAppendingString:@"\n"] dataUsingEncoding:4]]; [f closeFile]; }
@implementation FakePanel
- (NSMethodSignature *)methodSignatureForSelector:(SEL)s { return [super methodSignatureForSelector:s] ?: [NSOpenPanel instanceMethodSignatureForSelector:s] ?: [NSMethodSignature signatureWithObjCTypes:"v@:"]; }
- (void)forwardInvocation:(NSInvocation *)i { NSString *n = NSStringFromSelector(i.selector); NSString *x = @"";
  if (i.methodSignature.numberOfArguments > 2 && [i.methodSignature getArgumentTypeAtIndex:2][0] == '@') { __unsafe_unretained id o; [i getArgument:&o atIndex:2]; x = [o description]; }
  note([NSString stringWithFormat:@"%@ %@", n, x]); if (i.methodSignature.methodReturnLength) { char b[64] = {0}; [i setReturnValue:b]; } }
- (NSInteger)runModal { note(self.isOpen ? @"RUN open" : @"RUN save"); return paths().count ? 1 : 0; }
- (NSURL *)URL { return paths().firstObject; }
- (NSArray *)URLs { return paths(); }
@end
static id mk(id c, SEL s) { FakePanel *p = [FakePanel new]; p.isOpen = s == @selector(openPanel); return p; }
__attribute__((constructor)) static void go(void) { [[NSFileManager defaultManager] createFileAtPath:@"/tmp/panel.log" contents:nil attributes:nil];
  class_replaceMethod(object_getClass([NSSavePanel class]), @selector(savePanel), (IMP)mk, "@@:"); class_replaceMethod(object_getClass([NSOpenPanel class]), @selector(openPanel), (IMP)mk, "@@:"); unsetenv("DYLD_INSERT_LIBRARIES"); }
X
clang -fobjc-arc -dynamiclib -framework AppKit fake.m -o fake.dylib 2>&1 | grep error; ls -la fake.dylib
for i in 1 2 3 4 5 6 7 8; do pgrep -x camtux >/dev/null || break; sleep 5; done; pgrep -x camtux; ls -la ~/Library/Caches/camtux/crash.log
procs; tail -c 300 ~/Library/Caches/camtux/crash.log | head -3; grep -c panicked ~/Library/Caches/camtux/crash.log
T 10 osascript -e 'tell application "TextEdit" to quit saving no'; pgrep -x TextEdit
