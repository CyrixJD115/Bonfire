// Typed client for the Bonfire API (`/api/v1`). Every request carries `x-bonfire`
// (the server's CSRF guard) and the session cookie.

export type Status = 'protected' | 'changed' | 'unprotected' | 'no_saves';

export interface Game {
	id: number;
	key: string;
	title: string;
	launcher: string;
	store_id: string;
	steam_app_id: number | null;
	install_dir: string | null;
	wine_prefix: string | null;
	platform: string;
	manifest_name: string | null;
	tracked: boolean;
	favorite: boolean;
	hidden: boolean;
	installed: boolean;
	custom: boolean;
	include: string[];
	exclude: string[];
	first_seen: string;
	last_seen: string;
	save_count: number;
	save_bytes: number;
	save_files: number;
	saves_modified_at: string | null;
	backup_count: number;
	last_backup_at: string | null;
	last_backup_id: number | null;
	backups_bytes: number;
	status: Status;
	has_art: boolean;
	user_id: number;
	played_seconds: number;
	last_played_at: string | null;
}

export interface SaveLocation {
	id: number;
	game_id: number;
	path: string;
	origin: 'manifest' | 'launcher' | 'steam_cloud' | 'steam_autocloud' | 'user';
	tags: string[];
	exists: boolean;
	is_dir: boolean;
	files: number;
	bytes: number;
	modified_at: string | null;
	enabled: boolean;
}

export interface Backup {
	id: number;
	game_id: number;
	game_title: string;
	game_key: string;
	device_id: string;
	device_name: string;
	generation: number;
	created_at: string;
	path: string;
	size: number;
	original_size: number;
	file_count: number;
	compression: string;
	level: number;
	content_hash: string;
	file_hash: string;
	status: 'ok' | 'verified' | 'corrupt' | 'missing';
	trigger: string;
	note: string;
	pinned: boolean;
	verified_at: string | null;
	hub_id: number | null;
	source: string;
	data_hash: string;
	user_id: number;
}

export interface BonfireEvent {
	id: number;
	ts: string;
	level: 'info' | 'success' | 'warning' | 'error';
	kind: string;
	game_id: number | null;
	message: string;
	data: unknown;
	user_id: number | null;
}

export interface EngineStatus {
	scanning: boolean;
	backing_up: number[];
	restoring: number[];
	last_scan_at: string | null;
	watching: number;
	running_games: number[];
	pending_games: number[];
	paused: boolean;
	hub_connected: boolean | null;
}

export interface LauncherStatus {
	launcher: string;
	label: string;
	enabled: boolean;
	detected: boolean;
	roots: string[];
	games: number;
	with_saves: number;
	error: string | null;
}

export interface ArchiveInfo {
	version: number;
	created_at: string;
	algorithm: string;
	level: number;
	original_size: number;
	content_hash: string;
	file_count: number;
	files: { path: string; size: number; mtime: number }[];
	source: Record<string, unknown>;
	compressed_size: number | null;
}

export interface Device {
	id: string;
	name: string;
	platform: string;
	is_local: boolean;
	last_seen_at: string | null;
	created_at: string;
	backup_count: number;
	backup_bytes: number;
}

export interface User {
	id: number;
	username: string;
	display_name: string;
	role: 'admin' | 'member';
	quota_bytes: number;
	disabled: boolean;
	has_password: boolean;
	created_at: string;
	used_bytes: number;
	games: number;
	devices: number;
}

export interface FileChange {
	path: string;
	change: 'added' | 'removed' | 'modified';
	old_size: number | null;
	new_size: number | null;
	old_mtime: number | null;
	new_mtime: number | null;
}

export interface Diff {
	changes: FileChange[];
	added: number;
	removed: number;
	modified: number;
	unchanged: number;
	touched: number;
	old_bytes: number;
	new_bytes: number;
}

export interface Changes {
	game_id: number;
	base_backup_id: number | null;
	base_created_at: string | null;
	approximate: boolean;
	diff: Diff;
	running: boolean;
	held: string | null;
}

export interface PlaySession {
	id: number;
	game_id: number;
	device_id: string;
	started_at: string;
	ended_at: string | null;
	seconds: number;
}

export interface SteamFacts {
	app_id: number;
	name: string;
	kind: string;
	developer: string;
	publisher: string;
	release_date: number | null;
	genres: string[];
	oslist: string;
	controller_support: string;
	deck_compatibility: number | null;
	metacritic_score: number | null;
	review_percentage: number | null;
	cloud_quota: number | null;
	cloud_max_files: number | null;
	cloud_rules: number;
	cloud_ui_hidden: boolean;
	has_steam_cloud_category: boolean;
	homepage: string;
}

export interface GameInfo {
	game_id: number;
	steam: SteamFacts | null;
	steam_cloud: 'yes' | 'no' | null;
	playtime_minutes: number | null;
	steam_last_played: number | null;
	bonfire_played_seconds: number;
	sessions: PlaySession[];
	protondb: { tier: string | null; trending_tier: string | null; best_tier: string | null; score: number | null; confidence: string | null; total: number | null } | null;
	manifest: { name: string; steam: number[]; gog: number[]; rules: number; cloud: string[] } | null;
	save_sources: string[];
	links: Record<string, string> | null;
	size_history: { at: string; original: number; stored: number }[];
}

export interface Activity {
	days: { day: string; count: number; bytes: number }[];
	by_game: { title: string; game_id: number; bytes: number; count: number }[];
}

export interface AuthStatus {
	authenticated: boolean;
	via: string;
	user: User | null;
	admin: boolean;
	local: boolean;
	has_admin: boolean;
	setup_required: boolean;
	hub_enabled: boolean;
	version: string;
	device_name: string;
}

export class ApiError extends Error {
	constructor(
		public status: number,
		message: string
	) {
		super(message);
	}
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
	const res = await fetch(`/api/v1${path}`, {
		method,
		credentials: 'same-origin',
		headers: {
			'x-bonfire': '1',
			...(body !== undefined ? { 'content-type': 'application/json' } : {})
		},
		body: body !== undefined ? JSON.stringify(body) : undefined
	});
	if (!res.ok) {
		let msg = `${res.status} ${res.statusText}`;
		try {
			const j = await res.json();
			if (j?.error) msg = j.error;
		} catch {
			/* not JSON */
		}
		if (res.status === 401) window.dispatchEvent(new CustomEvent('bonfire:unauthorized'));
		throw new ApiError(res.status, msg);
	}
	return (await res.json()) as T;
}

/* eslint-disable @typescript-eslint/no-explicit-any -- untyped calls opt out with `any` */
export const api = {
	get: <T = any>(p: string) => request<T>('GET', p),
	post: <T = any>(p: string, body: unknown = {}) => request<T>('POST', p, body),
	put: <T = any>(p: string, body: unknown) => request<T>('PUT', p, body),
	patch: <T = any>(p: string, body: unknown) => request<T>('PATCH', p, body),
	del: <T = any>(p: string) => request<T>('DELETE', p)
};

export const artUrl = (gameId: number, kind: 'grid' | 'hero' | 'logo' | 'icon') =>
	`/api/v1/games/${gameId}/art/${kind}`;
