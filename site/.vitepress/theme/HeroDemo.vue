<script setup lang="ts">
import { withBase } from "vitepress";
</script>

<template>
  <div class="hero-demo">
    <video
      class="home-screenshot"
      autoplay
      loop
      muted
      playsinline
      :poster="withBase('/demo-poster.png')"
      aria-label="A cryogenic transfer line chills down: the canvas colors each station by temperature as the quench front moves down the line, and the plot follows the wall temperature."
    >
      <source :src="withBase('/demo.webm')" type="video/webm" />
      <source :src="withBase('/demo.mp4')" type="video/mp4" />
    </video>
  </div>
</template>

<style scoped>
.hero-demo {
  max-width: 1152px;
  margin: 0 auto;
  padding: 0 24px 48px;
}
@media (min-width: 640px) {
  .hero-demo {
    padding: 0 48px 56px;
  }
}
@media (min-width: 960px) {
  .hero-demo {
    padding: 0 64px 64px;
  }
}
</style>
