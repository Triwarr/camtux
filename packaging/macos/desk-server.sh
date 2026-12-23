#!/bin/bash
# Lets a tester far away work on a throwaway Mac on GitHub: runs the scripts
# that arrive on the branch desk-in-N one after the other, and sends what they
# print and the files they leave in $OUT back on desk-out-N.
N=$1
cd "$RUNNER_TEMP"
URL="https://x-access-token:$GH_TOKEN@github.com/$GITHUB_REPOSITORY.git"
git clone -q --depth 1 --branch "desk-in-$N" "$URL" in || exit 1
rm -rf out; git init -q out; git -C out remote add origin "$URL"; git -C out checkout -q -b "desk-out-$N"
git -C out config user.name desk; git -C out config user.email desk@localhost
export REPO=$GITHUB_WORKSPACE
echo ready > out/ready.txt; git -C out add -A; git -C out commit -qm ready; git -C out push -qf origin "desk-out-$N"
last=0
end=$((SECONDS + 5 * 3600))
idle=$SECONDS
while [ $SECONDS -lt $end ] && [ $((SECONDS - idle)) -lt 4500 ]; do
  git -C in fetch -q --depth 1 origin "desk-in-$N" 2>/dev/null && git -C in reset -q --hard FETCH_HEAD
  [ -f in/stop ] && break
  n=$((last + 1))
  if [ -f "in/$n.sh" ]; then
    idle=$SECONDS
    export OUT=$RUNNER_TEMP/out/$n; mkdir -p "$OUT"
    (cd "$HOME" && perl -e 'alarm shift; exec @ARGV' "$(cat "in/$n.limit" 2>/dev/null || echo 120)" bash "$RUNNER_TEMP/in/$n.sh") > "$OUT/log.txt" 2>&1
    echo "exit $?" >> "$OUT/log.txt"
    # (only the last results, or this grows without end)
    rm -rf "out/$((n - 3))"
    git -C out add -A; git -C out commit -qm "$n"; git -C out push -qf origin "desk-out-$N"
    last=$n
  else
    sleep 2
  fi
done
true
