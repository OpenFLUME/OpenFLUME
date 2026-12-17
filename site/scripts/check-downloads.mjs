// node scripts/check-downloads.mjs (npm test): the download button's
// platform detection and asset matching.
import assert from "node:assert/strict";
import { detectPlatform, pickAssets, versionOf } from "../.vitepress/theme/downloads.js";

const nav = (platform, userAgent = "", extra = {}) => ({ platform, userAgent, ...extra });

assert.equal(detectPlatform(nav("MacIntel", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)")), "mac");
assert.equal(detectPlatform({ userAgentData: { platform: "macOS", mobile: false }, platform: "MacIntel" }), "mac");
assert.equal(detectPlatform(nav("MacIntel", "Mozilla/5.0 (Macintosh)", { maxTouchPoints: 5 })), "unknown", "iPadOS");
assert.equal(detectPlatform(nav("Win32", "Mozilla/5.0 (Windows NT 10.0; Win64; x64)")), "windows");
assert.equal(detectPlatform({ userAgentData: { platform: "Windows", mobile: false } }), "windows");
assert.equal(detectPlatform(nav("Linux x86_64", "Mozilla/5.0 (X11; Linux x86_64)")), "linux");
assert.equal(detectPlatform(nav("Linux aarch64", "Mozilla/5.0 (X11; Linux aarch64)")), "unknown", "ARM Linux");
assert.equal(detectPlatform(nav("Linux armv8l", "Mozilla/5.0 (Linux; Android 14)")), "unknown", "Android");
assert.equal(detectPlatform(nav("iPhone", "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0)")), "unknown");
assert.equal(detectPlatform({ userAgentData: { platform: "Chrome OS" }, userAgent: "Mozilla/5.0 (X11; CrOS x86_64)" }), "unknown");
assert.equal(detectPlatform(nav("", "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_0)")), "mac", "no platform: the user agent");
assert.equal(detectPlatform(undefined), "unknown");
// It must run on its own, as the inlined <head> script does.
assert.equal(new Function("navigator", `return (${detectPlatform})(navigator)`)(nav("Win32")), "windows");

const url = (name) => ({ name, browser_download_url: `https://example.test/${name}` });
const release = {
  tag_name: "v0.5.1",
  assets: [
    "openflume-0.5.1-x86_64-apple-darwin.tar.gz",
    "OpenFLUME-0.5.1-aarch64.dmg",
    "OpenFLUME-aarch64.dmg",
    "OpenFLUME-0.5.1-x86_64.dmg",
    "OpenFLUME-0.5.1-x86_64.msi",
    "openflume_0.5.1_amd64.deb",
    "openflume_amd64.deb",
    "OpenFLUME-0.5.1-x86_64.AppImage",
    "SHA256SUMS",
  ].map(url),
};
assert.deepEqual(pickAssets(release), {
  macArm: "https://example.test/OpenFLUME-aarch64.dmg",
  macIntel: "https://example.test/OpenFLUME-0.5.1-x86_64.dmg",
  windows: "https://example.test/OpenFLUME-0.5.1-x86_64.msi",
  deb: "https://example.test/openflume_amd64.deb",
  appImage: "https://example.test/OpenFLUME-0.5.1-x86_64.AppImage",
});
assert.deepEqual(pickAssets({ assets: [url("openflume-0.5.0-x86_64-pc-windows-msvc.zip")] }), {}, "CLI only");
assert.deepEqual(pickAssets(null), {});
assert.equal(versionOf(release), "0.5.1");
assert.equal(versionOf({ tag_name: "nightly" }), "");
console.log("download button: all checks passed");
