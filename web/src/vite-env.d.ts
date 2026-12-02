/// <reference types="vite/client" />

interface ImportMetaEnv {
  /** `static` reads prebuilt JSON from /data; anything else uses the local API. */
  readonly VITE_DATA_MODE?: 'static' | 'api'
}

interface ImportMeta {
  readonly env: ImportMetaEnv
}
