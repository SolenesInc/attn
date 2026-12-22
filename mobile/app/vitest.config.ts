import { NativeVitest } from '@effect/ui-native/node'
import { defineConfig } from 'vitest/config'

export default defineConfig({
  plugins: [NativeVitest.plugin({ platform: 'android' })],
  resolve: { dedupe: ['effect', '@noble/curves', '@noble/hashes'] },
  test: { include: ['src/**/*.test.ts', 'web/**/*.test.ts'], env: { EXPO_PUBLIC_ATTN_CHATS: '1' } },
})
