<script setup lang="ts">
// The home hero's buttons: a download for the visitor's platform, then the
// frontmatter's `hero.links`. Every platform's button is in the HTML, and
// <html data-os> (set in <head> by config.mts) shows one, so the hero never
// shifts. Each link opens the release page until the GitHub API names the
// package; if that request fails, it stays there.
import { onMounted, reactive, ref } from "vue";
import { useData } from "vitepress";
import { VPButton } from "vitepress/theme-without-fonts";
import { LATEST_API, RELEASES_PAGE, pickAssets, versionOf } from "./downloads.js";

const { frontmatter } = useData();
const href = reactive({
  macArm: RELEASES_PAGE,
  macIntel: RELEASES_PAGE,
  windows: RELEASES_PAGE,
  deb: RELEASES_PAGE,
  appImage: RELEASES_PAGE,
});
const version = ref("");

onMounted(async () => {
  try {
    const response = await fetch(LATEST_API, {
      headers: { Accept: "application/vnd.github+json" },
    });
    if (!response.ok) return;
    const release = await response.json();
    Object.assign(href, pickAssets(release));
    version.value = versionOf(release);
  } catch {
    // Offline or rate-limited: the release page links stay.
  }
});
</script>

<template>
  <div v-if="frontmatter.hero?.links" class="hero-actions">
    <div class="actions">
      <div class="action">
        <VPButton class="dl dl-mac" tag="a" size="medium" theme="brand" text="Download for Mac" :href="href.macArm" target="_self" />
        <VPButton class="dl dl-windows" tag="a" size="medium" theme="brand" text="Download for Windows" :href="href.windows" target="_self" />
        <VPButton class="dl dl-linux" tag="a" size="medium" theme="brand" text="Download for Linux" :href="href.deb" target="_self" />
        <VPButton class="dl dl-unknown" tag="a" size="medium" theme="brand" text="Download OpenFLUME" :href="RELEASES_PAGE" target="_self" />
      </div>
      <div v-for="link in frontmatter.hero.links" :key="link.link" class="action">
        <VPButton tag="a" size="medium" theme="alt" :text="link.text" :href="link.link" :target="link.target" />
      </div>
    </div>
    <p class="dl-line">
      <span class="dl dl-mac">For Apple silicon · <a :href="href.macIntel">Intel Mac</a> · </span>
      <span class="dl dl-linux">.deb · <a :href="href.appImage">AppImage</a> · </span>
      <a :href="RELEASES_PAGE">{{ version ? `Version ${version}` : "Latest version" }} · Other platforms and the command line</a>
    </p>
    <p class="dl dl-mac dl-small">
      First launch: the app is not notarized yet. Open System Settings → Privacy &amp; Security and click Open Anyway, or on macOS 14 and earlier right-click the app and choose Open.
    </p>
    <p class="dl dl-windows dl-small">
      The installer is not signed yet. If SmartScreen warns, click More info, then Run anyway.
    </p>
  </div>
</template>

<style scoped>
.actions {
  display: flex;
  flex-wrap: wrap;
  margin: -6px;
  padding-top: 24px;
}
@media (min-width: 640px) {
  .actions {
    padding-top: 32px;
  }
}
.action {
  flex-shrink: 0;
  padding: 6px;
}
.hero-actions .dl {
  display: none;
}
:root[data-os="mac"] .dl-mac,
:root[data-os="windows"] .dl-windows,
:root[data-os="linux"] .dl-linux,
:root:not([data-os="mac"]):not([data-os="windows"]):not([data-os="linux"]) .dl-unknown {
  display: inline-block;
}
:root[data-os="mac"] p.dl-mac,
:root[data-os="windows"] p.dl-windows {
  display: block;
}
.dl-line,
.dl-small {
  margin: 12px 0 0;
  font-size: 14px;
  line-height: 20px;
  color: var(--vp-c-text-2);
}
.dl-small {
  margin-top: 4px;
  font-size: 13px;
  color: var(--vp-c-text-3);
}
.dl-line a {
  color: var(--vp-c-text-2);
  text-decoration: underline;
  text-underline-offset: 2px;
}
.dl-line a:hover {
  color: var(--vp-c-brand-1);
}
.hero-actions a:focus-visible {
  outline: 2px solid var(--vp-c-brand-1);
  outline-offset: 2px;
}
</style>
