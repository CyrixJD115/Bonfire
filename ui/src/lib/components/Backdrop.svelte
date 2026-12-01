<!-- The animated background: ember sparks, aurora, falling ash, stars or a horizon grid.
     Canvas effects pause when the tab is hidden and respect reduced motion. -->
<script lang="ts">
	import { prefs } from '#lib/prefs.svelte.ts';

	let canvas = $state<HTMLCanvasElement | null>(null);
	const mode = $derived(prefs.value.backdrop);
	const intensity = $derived(prefs.value.intensity / 100);
	const accent = $derived(prefs.value.accent);

	interface P {
		x: number;
		y: number;
		vx: number;
		vy: number;
		r: number;
		life: number;
		max: number;
		hue: number;
		tw: number;
	}

	function rgb(hex: string): [number, number, number] {
		const h = hex.replace('#', '');
		const n = parseInt(h.length === 3 ? h.split('').map((c) => c + c).join('') : h, 16);
		return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
	}

	$effect(() => {
		const c = canvas;
		const m = mode;
		const k = intensity;
		const [ar, ag, ab] = rgb(accent);
		if (!c || !['embers', 'ashfall', 'stars'].includes(m)) return;
		const ctx = c.getContext('2d');
		if (!ctx) return;
		const animate = prefs.animate;
		let w = 0;
		let h = 0;
		const dpr = Math.min(window.devicePixelRatio || 1, 2);
		const resize = () => {
			w = c.clientWidth;
			h = c.clientHeight;
			c.width = w * dpr;
			c.height = h * dpr;
			ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
		};
		resize();
		const count = Math.round((m === 'stars' ? 220 : m === 'ashfall' ? 90 : 70) * (0.25 + k));
		const spawn = (initial: boolean): P => {
			if (m === 'embers') {
				const max = 260 + Math.random() * 380;
				return {
					x: w * (0.15 + Math.random() * 0.7) + (Math.random() - 0.5) * w * 0.3,
					y: initial ? Math.random() * h : h + 10,
					vx: (Math.random() - 0.5) * 0.35,
					vy: -(0.35 + Math.random() * 0.9),
					r: 0.6 + Math.random() * 2.2,
					life: initial ? Math.random() * max : 0,
					max,
					hue: Math.random(),
					tw: Math.random() * Math.PI * 2
				};
			}
			if (m === 'ashfall') {
				return {
					x: Math.random() * w,
					y: initial ? Math.random() * h : -10,
					vx: 0.1 + Math.random() * 0.35,
					vy: 0.25 + Math.random() * 0.55,
					r: 0.8 + Math.random() * 2.4,
					life: 0,
					max: 1,
					hue: Math.random(),
					tw: Math.random() * Math.PI * 2
				};
			}
			return { x: Math.random() * w, y: Math.random() * h, vx: 0, vy: 0, r: Math.random() * 1.3 + 0.2, life: 0, max: 1, hue: Math.random(), tw: Math.random() * Math.PI * 2 };
		};
		let ps: P[] = Array.from({ length: count }, () => spawn(true));
		let raf = 0;
		let t = 0;
		const frame = () => {
			t += 1;
			ctx.clearRect(0, 0, w, h);
			if (m === 'embers') {
				ctx.globalCompositeOperation = 'lighter';
				for (const p of ps) {
					p.life += 1;
					p.tw += 0.05;
					p.x += p.vx + Math.sin(p.tw + p.y * 0.01) * 0.35;
					p.y += p.vy;
					const f = 1 - p.life / p.max;
					if (f <= 0 || p.y < -20) Object.assign(p, spawn(false));
					const a = Math.max(0, f) * (0.35 + 0.65 * Math.abs(Math.sin(p.tw))) * (0.4 + k * 0.6);
					// Hot core fading to the accent.
					const g = ctx.createRadialGradient(p.x, p.y, 0, p.x, p.y, p.r * 6);
					g.addColorStop(0, `rgba(255,${200 + p.hue * 55},${140 + p.hue * 60},${a})`);
					g.addColorStop(0.35, `rgba(${ar},${ag},${ab},${a * 0.55})`);
					g.addColorStop(1, `rgba(${ar},${ag},${ab},0)`);
					ctx.fillStyle = g;
					ctx.beginPath();
					ctx.arc(p.x, p.y, p.r * 6, 0, Math.PI * 2);
					ctx.fill();
				}
				ctx.globalCompositeOperation = 'source-over';
			} else if (m === 'ashfall') {
				for (const p of ps) {
					p.tw += 0.02;
					p.x += p.vx + Math.sin(p.tw) * 0.4;
					p.y += p.vy;
					if (p.y > h + 10 || p.x > w + 10) Object.assign(p, spawn(false), { x: Math.random() * w * 1.2 - w * 0.2 });
					ctx.fillStyle = `rgba(190,180,170,${(0.12 + p.hue * 0.25) * (0.4 + k * 0.6)})`;
					ctx.beginPath();
					ctx.ellipse(p.x, p.y, p.r, p.r * 0.6, p.tw, 0, Math.PI * 2);
					ctx.fill();
				}
			} else {
				for (const p of ps) {
					p.tw += 0.015 + p.hue * 0.03;
					const a = (0.25 + 0.75 * Math.abs(Math.sin(p.tw))) * (0.35 + k * 0.65);
					ctx.fillStyle = p.hue > 0.85 ? `rgba(${ar},${ag},${ab},${a})` : `rgba(235,235,255,${a * 0.8})`;
					ctx.beginPath();
					ctx.arc(p.x, p.y, p.r, 0, Math.PI * 2);
					ctx.fill();
				}
				// The odd shooting star.
				if (t % 600 === 0) ps.push({ ...spawn(true), vx: 6, vy: 2.5, r: 1.4, max: -1 });
				ps = ps.filter((p) => {
					if (p.max !== -1) return true;
					p.x += p.vx;
					p.y += p.vy;
					ctx.strokeStyle = `rgba(255,255,255,0.6)`;
					ctx.beginPath();
					ctx.moveTo(p.x, p.y);
					ctx.lineTo(p.x - p.vx * 8, p.y - p.vy * 8);
					ctx.stroke();
					return p.x < w + 50 && p.y < h + 50;
				});
			}
			if (animate) raf = requestAnimationFrame(frame);
		};
		frame();
		const onVis = () => {
			cancelAnimationFrame(raf);
			if (!document.hidden && animate) raf = requestAnimationFrame(frame);
		};
		document.addEventListener('visibilitychange', onVis);
		window.addEventListener('resize', resize);
		return () => {
			cancelAnimationFrame(raf);
			document.removeEventListener('visibilitychange', onVis);
			window.removeEventListener('resize', resize);
		};
	});
</script>

<div class="pointer-events-none fixed inset-0 -z-10 overflow-hidden bg-ash-950" aria-hidden="true">
	<!-- A warm glow at the bottom, like the fire is just off-screen. -->
	<div
		class="absolute inset-x-0 bottom-0 h-[60vh]"
		style="background: radial-gradient(ellipse 70% 60% at 50% 110%, color-mix(in oklab, var(--accent) {Math.round(10 + intensity * 22)}%, transparent), transparent 70%);"
	></div>
	{#if mode === 'aurora'}
		<div class="absolute inset-0" style="opacity: {0.25 + intensity * 0.6}; filter: blur(70px);">
			<div class="absolute -top-1/4 -left-1/4 size-[70vmax] rounded-full" style="background: radial-gradient(circle, color-mix(in oklab, var(--accent) 55%, transparent), transparent 60%); animation: aurora 26s ease-in-out infinite;"></div>
			<div class="absolute -right-1/4 -bottom-1/3 size-[65vmax] rounded-full" style="background: radial-gradient(circle, color-mix(in oklab, var(--accent) 35%, #6366f1 30%), transparent 60%); animation: aurora 34s ease-in-out infinite reverse;"></div>
			<div class="absolute top-1/4 left-1/3 size-[45vmax] rounded-full" style="background: radial-gradient(circle, color-mix(in oklab, #14b8a6 35%, transparent), transparent 60%); animation: aurora 40s ease-in-out infinite;"></div>
		</div>
	{:else if mode === 'grid'}
		<div class="absolute inset-x-0 bottom-0 h-[55vh] [perspective:420px]" style="opacity: {0.2 + intensity * 0.6};">
			<div
				class="absolute inset-0 origin-bottom [transform:rotateX(62deg)]"
				style="background-image: linear-gradient(color-mix(in oklab, var(--accent) 45%, transparent) 1px, transparent 1px), linear-gradient(90deg, color-mix(in oklab, var(--accent) 45%, transparent) 1px, transparent 1px); background-size: 48px 48px; animation: grid-pan 2.4s linear infinite; mask-image: linear-gradient(to top, black 10%, transparent 90%);"
			></div>
		</div>
	{:else if mode !== 'none'}
		<canvas bind:this={canvas} class="absolute inset-0 size-full"></canvas>
	{/if}
	<!-- Film grain keeps big gradients from banding. -->
	<div class="absolute inset-0 opacity-[0.035] mix-blend-overlay" style="background-image: url(&quot;data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='160' height='160'%3E%3Cfilter id='n'%3E%3CfeTurbulence type='fractalNoise' baseFrequency='0.85' numOctaves='3'/%3E%3C/filter%3E%3Crect width='100%25' height='100%25' filter='url(%23n)'/%3E%3C/svg%3E&quot;);"></div>
</div>
