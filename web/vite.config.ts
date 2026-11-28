import react from '@vitejs/plugin-react'
import { defineConfig } from 'vite'

// The Rust API runs on 8787 in development; Vite forwards /api to it.
export default defineConfig({
  plugins: [react()],
  server: {
    port: 5173,
    proxy: { '/api': 'http://127.0.0.1:8787' },
  },
})
