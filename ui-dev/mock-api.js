/* Fake `window.api` so the UI can be developed in a normal browser (no Rust, no Windows).
   Options via URL: ?nogames  ?empty  ?signedout  ?unsaved  ?many ?nolauncher ?game  (the "Smurf" profile plays an old password-protected one;
   ?game pretends a game started by the Launcher is running, so switching and saving ask what to do with it);
   ?stw-empty is a day with no Save the World missions, ?stw-fail makes the mission refresh fail */
(() => {
  const q = new URLSearchParams(location.search);
  const ago = (min) => { const d = new Date(Date.now() - min * 60000); const p = (n) => String(n).padStart(2, '0'); return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`; };
  let profiles = q.has('empty') ? [] : [
    { name: 'Main account', username: 'a1b2c3d4e5f60718293a4b5c6d7e8f90', saved: ago(60 * 24 * 40), lastUsed: ago(25), avatar: null, legacy: false, pinned: true, hue: null },
    { name: 'Ava', username: 'b2c3d4e5f60718293a4b5c6d7e8f90a1', saved: ago(60 * 24 * 9), lastUsed: ago(60 * 30), avatar: null, legacy: false, pinned: false, hue: 320 },
    { name: 'Smurf', username: 'c3d4e5f60718293a4b5c6d7e8f90a1b2', saved: ago(60 * 24 * 3), lastUsed: null, avatar: null, legacy: true, pinned: false, hue: null },
    { name: 'Luke – Fortnite', username: 'd4e5f60718293a4b5c6d7e8f90a1b2c3', saved: ago(60 * 24 * 90), lastUsed: ago(60 * 24 * 6), avatar: null, legacy: false, pinned: false, hue: 175 },
  ];
  if (q.has('many')) ['Kate', 'Ben', 'Olivia – Rocket League', 'Mike'].forEach((n, i) => profiles.push({ name: n, username: `e${i}e5f60718293a4b5c6d7e8f90a1b2c3d4`, saved: ago(60 * 24 * (i + 5)), lastUsed: ago(60 * 24 * (i + 8)), avatar: null, legacy: false, pinned: false, hue: null }));
  let settings = { launchAfterSwitch: true, closeToTray: false, quickGames: ['fn:fortnite:Fortnite'], quickGame: null, confirmGameClose: true, epicPath: '', resolvedEpicPath: 'C:\\Program Files (x86)\\Epic Games\\Launcher\\Portal\\Binaries\\Win32\\EpicGamesLauncher.exe', stwMissions: null };
  if (q.has('nolauncher')) settings.resolvedEpicPath = '';
  let active = q.has('empty') || q.has('signedout') || q.has('unsaved') ? null : 'Main account';
  let running = true;
  const games = [
    { id: 'fn:fortnite:Fortnite', name: 'Fortnite' },
    { id: 'ns:rl:RocketLeague', name: 'Rocket League' },
    { id: 'ns:ff:Fall Guys', name: 'Fall Guys' },
  ];
  /* Save the World. The real v7 endpoint always sends both icon images and, for the missions it lists,
     their artwork; a day with no missions still carries the icons (and `reason: "error"` when scraping
     failed). The mock inlines SVG data URLs so the preview works under `img-src 'self' data:`. */
  const svg = (inner) => `data:image/svg+xml,${encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">${inner}</svg>`)}`;
  const stwIcons = {
    vbucks: svg('<circle cx="32" cy="32" r="25" fill="#1f6feb" stroke="#8ec2ff" stroke-width="3"/><path d="M23 21l9 22 9-22h-7l-2 6-2-6z" fill="#fff"/>'),
    powerLevel: svg('<path d="M37 4L14 37h13l-4 23 23-33H33z" fill="#f0c66f"/>'),
  };
  const stwArt = {
    'ride-the-lightning': svg('<rect width="64" height="64" fill="#241b3f"/><circle cx="32" cy="30" r="13" fill="#b98cff"/><path d="M33 40l-9 18h7v6l11-16h-7l5-8z" fill="#ffd166"/>'),
    'fight-the-storm': svg('<rect width="64" height="64" fill="#12263f"/><path d="M16 48l16-30 16 30z" fill="#5aa9ff"/><circle cx="32" cy="14" r="6" fill="#ffd166"/>'),
  };
  const stwBoard = (lang) => q.has('stw-empty') ? {
    totalVbucks: 0,
    missions: [],
    assets: { missions: {}, icons: stwIcons },
    updatedAt: new Date().toISOString(),
    locale: lang,
  } : {
    totalVbucks: 50,
    missions: [
      {
        powerLevel: 40,
        vbucks: 20,
        zone: lang === 'es' ? 'Valle Latoso' : 'Canny Valley',
        biome: lang === 'es' ? 'Desierto' : 'Desert',
        name: lang === 'es' ? 'Cabalgata del rayo' : 'Ride the Lightning',
        assetId: 'ride-the-lightning',
      },
      {
        powerLevel: 9,
        vbucks: 30,
        zone: lang === 'es' ? 'Bosque Pedregoso' : 'Stonewood',
        biome: lang === 'es' ? 'Los Suburbios' : 'Suburbs',
        name: lang === 'es' ? 'Lucha contra una tormenta de categoría 1' : 'Fight the Storm',
        assetId: 'fight-the-storm',
      },
    ],
    assets: { missions: stwArt, icons: stwIcons },
    updatedAt: new Date().toISOString(),
    locale: lang,
  };
  const snap = () => ({ version: '2.4.0', portable: q.has('portable'), profiles: structuredClone(profiles), settings: { ...settings } });
  const ok = (data) => new Promise((r) => setTimeout(() => r({ ok: true, data }), 150));
  const fail = (error) => new Promise((r) => setTimeout(() => r({ ok: false, error }), 150));
  const find = (n) => profiles.find((p) => p.name === n);
  // What the core answers while a game is open and the user has not chosen yet (`game` is 'keep' or 'close').
  let gameOpen = q.has('game');
  const askGame = (game) => {
    if (!gameOpen || !running) return null;
    if (game === 'close') gameOpen = false;
    return game ? null : { code: 'game_running', message: 'A game started by the Launcher is running: FortniteLauncher.exe.', detail: 'FortniteLauncher.exe' };
  };
  window.api = {
    state: () => ok(snap()),
    checkUpdate: () => q.has('offline') ? fail({ code: 'update_network' }) : ok({
      version: q.has('update') ? '2.4.1' : '2.4.0', newer: q.has('update'),
      publishedAt: '2026-12-10T10:00:00Z', page: 'https://github.com/shdwgod/Epic-Account-Manager/releases',
      asset: q.has('portable') ? 'Portable_Epic-Account-Manager.zip' : 'Epic-Account-Manager_Setup.exe',
      sha256: 'a'.repeat(64),
    }),
    downloadUpdate: () => q.has('corrupt') ? fail({ code: 'update_unverified' }) : ok(true),
    openRelease: () => ok(true),
    openUpdateFolder: () => ok(true),
    refreshStw: (lang) => new Promise((resolve) => setTimeout(() => {
      if (q.has('stw-fail')) {
        resolve({ ok: false, error: { code: 'stw_fetch_failed', message: 'Could not refresh Save the World missions.', detail: 'The mock was asked to fail (?stw-fail).' } });
        return;
      }
      settings.stwMissions = stwBoard(lang);
      resolve({ ok: true, data: snap() });
    }, 350)),
    status: () => { const username = q.has('signedout') ? null : q.has('unsaved') ? 'ffffffffffff00000000' : (find(active)?.username ?? null); return ok({ username, displayName: username ? (q.has('unsaved') ? 'shdwlol' : active) : null, activeProfile: active, epicRunning: running }); },
    save: (name, game) => {
      const asked = askGame(game);
      if (asked) return fail(asked);
      // The real core names a new profile after the display name from auth.json.
      const cur = q.has('unsaved') ? { username: 'ffffffffffff00000000' } : active && find(active);
      const ex = name ? find(name) : profiles.find((p) => p.username === cur?.username);
      if (name && !ex) return fail('Profile does not exist.');
      let saved;
      if (ex) { Object.assign(ex, { saved: ago(0), legacy: false }); saved = ex.name; }
      else { saved = 'shdwlol'; for (let i = 2; find(saved); i++) saved = `shdwlol (${i})`; profiles.push({ name: saved, username: cur?.username || 'new' + Date.now(), saved: ago(0), lastUsed: null, avatar: null, legacy: false, pinned: false, hue: null }); }
      active = saved;
      return ok({ ...snap(), saved });
    },
    switchTo: (name, game) => { const p = find(name); if (!p) return fail('Profile does not exist.'); if (p.legacy) return fail('This profile was saved with a password by an older version. Sign in to that account and save it again.'); const asked = askGame(game); if (asked) return fail(asked); p.lastUsed = ago(0); active = name; running = settings.launchAfterSwitch; return new Promise((r) => setTimeout(() => r({ ok: true, data: snap() }), 1200)); },
    rename: (o, n) => { const p = find(o); if (!p) return fail('Profile does not exist.'); if (find(n)) return fail('A profile with this name already exists.'); p.name = n; if (active === o) active = n; return ok(snap()); },
    remove: (name) => { profiles = profiles.filter((p) => p.name !== name); if (active === name) active = null; return ok(snap()); },
    games: () => ok(q.has('nogames') ? [] : games.map(({ id, name }) => ({ id, name, icon: null }))),
    settings: (patch) => { Object.assign(settings, patch); if (!settings.quickGames.includes(settings.quickGame)) settings.quickGame = null; if (patch.epicPath === '') settings.resolvedEpicPath = 'C:\\Program Files (x86)\\Epic Games\\Launcher\\Portal\\Binaries\\Win32\\EpicGamesLauncher.exe'; return ok(snap()); },
    browse: () => ok(null),
    launch: () => { running = true; return ok(true); },
    pickImage: () => ok(null),
    setAvatar: (name, avatar) => { find(name).avatar = avatar; return ok(snap()); },
    setMeta: (name, { newName = name, ...meta }) => {
      const profile = find(name);
      if (!profile) return fail('Profile does not exist.');
      if (newName !== name && find(newName)) return fail('A profile with this name already exists.');
      Object.assign(profile, meta, { name: newName });
      if (active === name) active = newName;
      return ok(snap());
    },
    openDataFolder: () => ok(true),
    tray: (menu) => { window.__trayMenu = menu; return ok(null); },
    showWindow: () => { window.__windowShown = (window.__windowShown || 0) + 1; return ok(null); },
  };
})();
