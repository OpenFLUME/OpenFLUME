// The home page's download button: which package suits the visitor, and
// where the latest release keeps it. Pure functions, so
// scripts/check-downloads.mjs tests them under Node.

export const RELEASES_PAGE = "https://github.com/OpenFLUME/OpenFLUME/releases/latest";
export const LATEST_API = "https://api.github.com/repos/OpenFLUME/OpenFLUME/releases/latest";

/**
 * "mac", "windows", "linux" or "unknown" for a `navigator`. The release has
 * desktop packages for macOS, Windows x86_64 and Linux x86_64 only, so
 * phones, tablets (iPadOS reports a Mac platform but has a touch screen),
 * ChromeOS and ARM Linux are "unknown".
 *
 * Self-contained: config.mts inlines its source into a <head> script, which
 * sets <html data-os> before the page renders.
 */
export function detectPlatform(nav) {
  var n = nav || {};
  var data = n.userAgentData || {};
  var platform = String(data.platform || n.platform || "").toLowerCase();
  var ua = String(n.userAgent || "").toLowerCase();
  if (data.mobile || /android|iphone|ipad|ipod|cros/.test(ua)) return "unknown";
  if (!platform) platform = ua;
  if (/^mac|mac os x/.test(platform)) return (n.maxTouchPoints || 0) > 1 ? "unknown" : "mac";
  if (/^win|windows/.test(platform)) return "windows";
  if (/linux|x11/.test(platform) && !/aarch64|arm/.test(platform + " " + ua)) return "linux";
  return "unknown";
}

/**
 * The download URL of each package in a GitHub release object, for the
 * names release.yml gives them: `OpenFLUME-<version>-aarch64.dmg` and the
 * unversioned copy `OpenFLUME-aarch64.dmg`, and so on. The unversioned copy
 * wins. A package the release lacks is absent from the result.
 */
export function pickAssets(release) {
  var patterns = {
    macArm: /^OpenFLUME-(?:[0-9][^-]*-)?aarch64\.dmg$/,
    macIntel: /^OpenFLUME-(?:[0-9][^-]*-)?x86_64\.dmg$/,
    windows: /^OpenFLUME-(?:[0-9][^-]*-)?x86_64\.msi$/,
    deb: /^openflume_(?:[0-9][^_]*_)?amd64\.deb$/,
    appImage: /^OpenFLUME-(?:[0-9][^-]*-)?x86_64\.AppImage$/,
  };
  var assets = (release && release.assets) || [];
  var out = {};
  for (var key in patterns) {
    var matches = assets.filter(function (a) {
      return a && patterns[key].test(a.name) && a.browser_download_url;
    });
    // The unversioned name is the shortest.
    matches.sort(function (a, b) {
      return a.name.length - b.name.length;
    });
    if (matches.length) out[key] = matches[0].browser_download_url;
  }
  return out;
}

/** "0.5.1" for a release tagged v0.5.1, else "". */
export function versionOf(release) {
  var tag = (release && release.tag_name) || "";
  return /^v?\d/.test(tag) ? tag.replace(/^v/, "") : "";
}
