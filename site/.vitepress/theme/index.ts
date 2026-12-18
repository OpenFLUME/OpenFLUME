// theme-without-fonts drops VitePress's bundled Inter; fonts are self-hosted below.
import DefaultTheme from "vitepress/theme-without-fonts";
import type { Theme } from "vitepress";
import "@fontsource-variable/atkinson-hyperlegible-next/wght.css";
import "@fontsource-variable/atkinson-hyperlegible-next/wght-italic.css";
import "@fontsource-variable/atkinson-hyperlegible-mono/wght.css";
import { h } from "vue";
import BlogIndex from "./BlogIndex.vue";
import HeroActions from "./HeroActions.vue";
import HeroDemo from "./HeroDemo.vue";
import "./custom.css";

export default {
  extends: DefaultTheme,
  // The home hero's download buttons, then the demo video above the features.
  Layout: () =>
    h(DefaultTheme.Layout, null, {
      "home-hero-info-after": () => h(HeroActions),
      "home-features-before": () => h(HeroDemo),
    }),
  enhanceApp({ app }) {
    app.component("BlogIndex", BlogIndex);
  },
} satisfies Theme;
