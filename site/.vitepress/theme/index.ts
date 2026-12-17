// theme-without-fonts drops VitePress's bundled Inter; fonts are self-hosted below.
import DefaultTheme from "vitepress/theme-without-fonts";
import type { Theme } from "vitepress";
import "@fontsource-variable/atkinson-hyperlegible-next/wght.css";
import "@fontsource-variable/atkinson-hyperlegible-next/wght-italic.css";
import "@fontsource-variable/atkinson-hyperlegible-mono/wght.css";
import { h } from "vue";
import BlogIndex from "./BlogIndex.vue";
import HeroActions from "./HeroActions.vue";
import "./custom.css";

export default {
  extends: DefaultTheme,
  // The home hero's buttons, with the download for the visitor's platform.
  Layout: () =>
    h(DefaultTheme.Layout, null, { "home-hero-info-after": () => h(HeroActions) }),
  enhanceApp({ app }) {
    app.component("BlogIndex", BlogIndex);
  },
} satisfies Theme;
