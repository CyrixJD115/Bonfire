import { sveltekit } from '@sveltejs/kit/vite';
import adapter from '@sveltejs/adapter-static';
import { vitePreprocess } from '@sveltejs/vite-plugin-svelte';
import tailwindcss from '@tailwindcss/vite';
import { defineConfig } from 'vite';

const api = process.env.BONFIRE_API ?? 'http://127.0.0.1:21465';

export default defineConfig({
	plugins: [
		tailwindcss(),
		sveltekit({
			preprocess: vitePreprocess(),
			// A single-page app embedded in the Rust binary (crates/bonfire-server/src/ui.rs).
			adapter: adapter({ pages: 'build', assets: 'build', fallback: 'index.html', precompress: false, strict: true })
		})
	],
	server: {
		port: 17755,
		proxy: {
			'/api': { target: api, changeOrigin: false, ws: true }
		}
	}
});
