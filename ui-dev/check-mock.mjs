// Keeps the browser mock honest. Run from the repo root:  node ui-dev/check-mock.mjs
//
//  `node ui-dev/serve.mjs` serves ui/ against ui-dev/mock-api.js, so the mock is the backend the pages
//  are developed against. This check pins the parts renderer.js and tray.js rely on, for every scenario
//  the mock offers:
//
//   1. every call answers with the `{ ok, data | error }` envelope the Rust core sends;
//   2. `state()` carries the profile and settings fields the UI reads, including the Save the World
//      board (`settings.stwMissions`);
//   3. each URL flag keeps its meaning (?empty, ?signedout, ?unsaved, ?many, ?nogames, ?nolauncher,
//      ?game, ?stw-empty, ?stw-fail);
//   4. the mission board mirrors the real v7 API: icons are always sent, artwork only for the missions
//      listed, and a day with no missions is still a valid (empty) board.
import fs from 'node:fs';
import path from 'node:path';
import vm from 'node:vm';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const mock = fs.readFileSync(path.join(root, 'ui-dev', 'mock-api.js'), 'utf8');
const scenarios = ['', '?empty', '?signedout', '?unsaved', '?many', '?nogames', '?nolauncher', '?game', '?stw-empty', '?stw-fail'];
const problems = [];
let checks = 0;

const where = (flag) => flag || '(default)';
function expect(flag, condition, message) {
  checks += 1;
  if (!condition) problems.push(`${where(flag)}: ${message}`);
}

/* The mock is a classic script that fills window.api; load it the way serve.mjs serves it. */
function load(flag) {
  const sandbox = {
    window: {},
    location: { search: flag },
    URLSearchParams,
    structuredClone,
    setTimeout,
  };
  vm.runInNewContext(mock, sandbox, { filename: 'ui-dev/mock-api.js' });
  return sandbox.window;
}

/* The envelope renderer.js reads in `rpc`: `ok`, then `data` or `error`. */
function envelope(flag, reply) {
  expect(flag, reply !== null && typeof reply === 'object', 'reply is not an object');
  if (!reply || typeof reply !== 'object') return false;
  expect(flag, typeof reply.ok === 'boolean', 'reply.ok is missing');
  if (reply.ok) expect(flag, reply.data !== undefined, 'a successful reply has no data');
  else expect(flag, reply.error !== undefined, 'a failed reply has no error');
  return reply.ok === true;
}

const profileFields = ['name', 'username', 'saved', 'lastUsed', 'avatar', 'legacy', 'pinned', 'hue'];
const settingsFields = ['launchAfterSwitch', 'closeToTray', 'quickGames', 'quickGame', 'confirmGameClose', 'epicPath', 'resolvedEpicPath', 'stwMissions'];
const sumVbucks = (missions) => missions.reduce((total, mission) => total + mission.vbucks, 0);

function checkSnapshot(flag, data) {
  expect(flag, typeof data.version === 'string' && data.version.length > 0, 'state.version is not a version string');
  expect(flag, Array.isArray(data.profiles), 'state.profiles is not an array');
  expect(flag, data.settings !== null && typeof data.settings === 'object', 'state.settings is not an object');
  for (const field of settingsFields) expect(flag, field in (data.settings || {}), `state.settings.${field} is missing`);
  for (const profile of data.profiles) {
    for (const field of profileFields) expect(flag, field in profile, `profile "${profile.name}" has no ${field}`);
  }
}

/* What the app draws from `settings.stwMissions`, whichever language produced it. */
function checkBoard(flag, board, lang) {
  expect(flag, board !== null && typeof board === 'object', 'settings.stwMissions is not an object');
  if (!board || typeof board !== 'object') return;
  expect(flag, Array.isArray(board.missions), 'the board has no missions array');
  expect(flag, typeof board.totalVbucks === 'number', 'the board has no numeric totalVbucks');
  expect(flag, Array.isArray(board.missions) && board.totalVbucks === sumVbucks(board.missions), 'totalVbucks does not add up to the missions');
  expect(flag, !Number.isNaN(Date.parse(board.updatedAt)), 'updatedAt is not a date');
  expect(flag, board.locale === lang, 'locale does not match the requested language');
  const assets = board.assets || {};
  for (const icon of ['vbucks', 'powerLevel']) {
    expect(flag, typeof assets.icons?.[icon] === 'string' && assets.icons[icon].startsWith('data:image/'), `assets.icons.${icon} is not an inline image`);
  }
  const art = assets.missions || {};
  for (const mission of board.missions) {
    expect(flag, typeof mission.assetId === 'string' && mission.assetId.length > 0, 'a mission has no assetId');
    expect(flag, typeof art[mission.assetId] === 'string' && art[mission.assetId].startsWith('data:image/'), `mission "${mission.name}" has no artwork`);
  }
  expect(flag, Object.keys(art).length === board.missions.length, 'artwork is listed for missions that are not shown');
}

async function scenario(flag, run) {
  const win = load(flag);
  const api = win.api;
  expect(flag, api !== undefined, 'window.api is not defined');
  if (!api) return;
  for (const name of ['state', 'status', 'save', 'switchTo', 'rename', 'remove', 'games', 'settings', 'browse', 'launch', 'pickImage', 'setAvatar', 'setMeta', 'openDataFolder', 'tray', 'showWindow', 'refreshStw']) {
    expect(flag, typeof api[name] === 'function', `window.api.${name} is not a function`);
  }
  const state = await api.state();
  if (envelope(flag, state)) checkSnapshot(flag, state.data);
  await run({ flag, win, api, state: state.data });
}

try {
  await scenario('', async ({ flag, win, api, state }) => {
    expect(flag, state.profiles.length === 4, `expected 4 profiles, got ${state.profiles.length}`);

    const status = await api.status();
    if (envelope(flag, status)) {
      expect(flag, status.data.activeProfile === 'Main account', 'status.activeProfile is not the active profile');
      expect(flag, status.data.username === state.profiles[0].username, 'status.username does not match the active profile');
      expect(flag, status.data.epicRunning === true, 'status.epicRunning is not true');
    }

    const games = await api.games();
    if (envelope(flag, games)) {
      expect(flag, games.data.length === 3, `expected 3 games, got ${games.data.length}`);
      for (const game of games.data) expect(flag, typeof game.id === 'string' && typeof game.name === 'string', 'a game has no id/name');
    }

    const board = await api.refreshStw('en');
    if (envelope(flag, board)) checkBoard(flag, board.data.settings.stwMissions, 'en');
    const boardEs = await api.refreshStw('es');
    if (envelope(flag, boardEs)) {
      checkBoard(flag, boardEs.data.settings.stwMissions, 'es');
      expect(flag, boardEs.data.settings.stwMissions.missions[0].zone === 'Valle Latoso', 'the Spanish mission text was not used');
    }

    /* Settings patches answer with a new snapshot and normalize the quick game. */
    const kept = await api.settings({ quickGame: 'fn:fortnite:Fortnite' });
    if (envelope(flag, kept)) expect(flag, kept.data.settings.quickGame === 'fn:fortnite:Fortnite', 'a quick game the Launcher offers was dropped');
    const dropped = await api.settings({ quickGame: 'not-installed' });
    if (envelope(flag, dropped)) expect(flag, dropped.data.settings.quickGame === null, 'a quick game that is not offered was kept');
    const launcher = await api.settings({ epicPath: '' });
    if (envelope(flag, launcher)) expect(flag, launcher.data.settings.resolvedEpicPath.includes('EpicGamesLauncher.exe'), 'clearing epicPath did not restore the detected Launcher');

    /* Side effects the tray and the window rely on. */
    await api.tray({ accounts: [] });
    expect(flag, Array.isArray(win.__trayMenu?.accounts), 'tray() did not receive the menu');
    await api.showWindow();
    await api.showWindow();
    expect(flag, win.__windowShown === 2, 'showWindow() did not raise the window twice');

    /* Profile actions keep the snapshot consistent. */
    const renamed = await api.rename('Ava', 'Ava 2');
    if (envelope(flag, renamed)) expect(flag, renamed.data.profiles.some((p) => p.name === 'Ava 2'), 'rename did not rename the profile');
    const removed = await api.remove('Ava 2');
    if (envelope(flag, removed)) expect(flag, !removed.data.profiles.some((p) => p.name === 'Ava 2'), 'remove did not drop the profile');
    const saved = await api.save('Main account');
    if (envelope(flag, saved)) expect(flag, saved.data.saved === 'Main account', 'saving the active profile did not report its name');
    const legacy = await api.switchTo('Smurf');
    expect(flag, legacy?.ok === false, 'a password-protected profile was switched to');
    const missing = await api.switchTo('Nobody');
    expect(flag, missing?.ok === false, 'an unknown profile was switched to');
    const meta = await api.setMeta('Luke – Fortnite', { note: 'hello' });
    if (envelope(flag, meta)) expect(flag, meta.data.profiles.find((p) => p.name === 'Luke – Fortnite')?.note === 'hello', 'setMeta did not store the note');
    if (envelope(flag, await api.launch())) expect(flag, true, '');
  });

  await scenario('?empty', async ({ flag, api, state }) => {
    expect(flag, state.profiles.length === 0, '?empty still has profiles');
    const status = await api.status();
    if (envelope(flag, status)) {
      expect(flag, status.data.activeProfile === null, '?empty has an active profile');
      expect(flag, status.data.username === null, '?empty has a username');
    }
    /* The mission board is about the account signed in to the Launcher, not about saved profiles. */
    const board = await api.refreshStw('en');
    if (envelope(flag, board)) checkBoard(flag, board.data.settings.stwMissions, 'en');
  });

  await scenario('?signedout', async ({ flag, api, state }) => {
    expect(flag, state.profiles.length === 4, '?signedout dropped the saved profiles');
    const status = await api.status();
    if (envelope(flag, status)) {
      expect(flag, status.data.activeProfile === null, '?signedout has an active profile');
      expect(flag, status.data.username === null, '?signedout has a username');
    }
  });

  await scenario('?unsaved', async ({ flag, api }) => {
    const status = await api.status();
    if (envelope(flag, status)) {
      expect(flag, status.data.activeProfile === null, '?unsaved has an active profile');
      expect(flag, status.data.username === 'ffffffffffff00000000', '?unsaved has no signed-in username');
      expect(flag, status.data.displayName === 'shdwlol', '?unsaved has no display name');
    }
  });

  await scenario('?many', async ({ flag, state }) => {
    expect(flag, state.profiles.length === 8, `?many has ${state.profiles.length} profiles instead of 8`);
  });

  await scenario('?nogames', async ({ flag, api }) => {
    const games = await api.games();
    if (envelope(flag, games)) expect(flag, games.data.length === 0, '?nogames still lists games');
  });

  await scenario('?nolauncher', async ({ flag, state }) => {
    expect(flag, state.settings.resolvedEpicPath === '', '?nolauncher still resolves the Launcher');
  });

  await scenario('?game', async ({ flag, api }) => {
    const blocked = await api.switchTo('Ava');
    if (envelope(flag, blocked)) expect(flag, false, 'switching with a game open should ask first');
    expect(flag, blocked?.error?.code === 'game_running', 'the question does not use the game_running code');
    const closed = await api.switchTo('Ava', 'close');
    expect(flag, envelope(flag, closed), 'answering close did not complete the switch');
    const status = await api.status();
    if (envelope(flag, status)) expect(flag, status.data.activeProfile === 'Ava', 'the switch did not make Ava active');
  });

  await scenario('?stw-empty', async ({ flag, api }) => {
    const board = await api.refreshStw('en');
    if (envelope(flag, board)) {
      const missionBoard = board.data.settings.stwMissions;
      checkBoard(flag, missionBoard, 'en');
      expect(flag, missionBoard.missions.length === 0, '?stw-empty still lists missions');
      expect(flag, missionBoard.totalVbucks === 0, '?stw-empty still totals V-Bucks');
      expect(flag, Object.keys(missionBoard.assets.icons).length === 2, 'the empty board dropped the icons');
    }
  });

  await scenario('?stw-fail', async ({ flag, api, state }) => {
    const failed = await api.refreshStw('en');
    if (envelope(flag, failed)) expect(flag, false, '?stw-fail returned a board');
    expect(flag, failed?.error?.code === 'stw_fetch_failed', '?stw-fail does not use the stw_fetch_failed code');
    expect(flag, state.settings.stwMissions === null, '?stw-fail changed the stored board');
  });
} catch (error) {
  console.error(`error: the mock threw while being checked: ${error?.stack || error}`);
  process.exit(1);
}

for (const problem of problems) console.error(`error: ${problem}`);
if (problems.length) {
  console.error(`\n${problems.length} problem(s) in the browser mock.`);
  process.exit(1);
}
console.log(`Browser mock OK: ${scenarios.length} scenarios, ${checks} checks.`);
