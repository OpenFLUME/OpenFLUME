#!/bin/sh
# Generate a native-CoolProp spot-check table for a fluid on which
# coolprop-wasm hangs or aborts (see heos-native-spot.cpp).
#
#   scripts/rust-port/heos-native-spot.sh <CoolProp checkout (a3c74302, built in ./build)> <fluid>
#
# Output: crates/heos/tests/reference_native/<fluid>.json.gz
set -eu
cp_dir=$(cd "$1" && pwd)
fluid=$2
here=$(cd "$(dirname "$0")" && pwd)
out="$here/../../crates/heos/tests/reference_native"
mkdir -p "$out"
tmp=$(mktemp -d)
c++ -std=c++17 -O2 "$here/heos-native-spot.cpp" -I"$cp_dir" -I"$cp_dir/include" \
  -I"$cp_dir/externals/fmtlib/include" -I"$cp_dir/externals/Eigen" \
  -I"$cp_dir/externals/msgpack-c/include" -I"$cp_dir/boost_CoolProp" \
  -L"$cp_dir/build" -lCoolProp -o "$tmp/spot"
"$tmp/spot" "$fluid" | gzip -9n > "$out/$fluid.json.gz"
rm -rf "$tmp"
echo "wrote $out/$fluid.json.gz"
