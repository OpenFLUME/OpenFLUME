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

