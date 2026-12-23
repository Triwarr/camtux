export PATH="$REPO/ff:/usr/local/bin:/opt/homebrew/bin:$HOME/.cargo/bin:$PATH"
shot() { sleep ${2:-0.4}; screencapture -x "$OUT/$1.png" && sips -s format jpeg -s formatOptions 70 "$OUT/$1.png" --out "$OUT/$1.jpg" >/dev/null && rm "$OUT/$1.png"; }
kill -9 75243
mkdir -p ~/probe/src; cd ~/probe; cat > Cargo.toml <<'C'
[package]
name="probe"
version="0.1.0"
edition="2024"
[dependencies]
cpal="=0.18.2"
C
cat > src/main.rs <<'R'
use cpal::traits::*; use std::{thread::sleep,time::{Duration,SystemTime}};
fn step(s:&str){ sleep(Duration::from_secs(3)); println!("{} {s}", SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_millis()); }
fn main(){
 step("host"); let h=cpal::default_host();
 step("default_output_device"); let d=h.default_output_device().unwrap();
 step("default_output_config"); let c=d.default_output_config().unwrap();
 step("description"); println!("{:?}", d.description().map(|x|x.name().to_string()));
 step("build"); let s=d.build_output_stream::<f32,_,_>(c.config(), |o,_| o.fill(0.0), |e| println!("{e}"), None).unwrap();
 step("play"); s.play().unwrap();
 step("end"); drop(s); step("after");
}
R
cp $REPO/Cargo.lock .; cargo build 2>&1 | tail -2
log stream --style compact --predicate 'subsystem=="com.apple.TCC" AND eventMessage CONTAINS "Microphone"' > ~/tcc.log 2>&1 & L=$!
sleep 1; date; ./target/debug/probe; kill $L; grep -c . ~/tcc.log; cut -c1-260 ~/tcc.log | head -20
