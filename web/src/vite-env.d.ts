/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** `static` reads prebuilt JSON from /data; anything else uses the local API. */
  readonly VITE_DATA_MODE?: 'static' | 'api'
  /** Link for "Run locally for live mode" on the static site. */
  readonly VITE_README_URL?: string
}

interface ImportMeta {
  readonly env: ImportMetaEnv
}
