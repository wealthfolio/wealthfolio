/// <reference types="vite/client" />

// Build target selected in vite.config.ts (`BUILD_TARGET`, "tauri" by
// default, "web" for browser/server builds). Remote Mode only applies to a
// web build bundled in the Tauri shell.
declare const __BUILD_TARGET__: "tauri" | "web";
