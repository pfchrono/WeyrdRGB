// The RGB tab: looks for every light found on this PC (/api/rgb, state.rgb).
window.RgbTab = function (h) {
  var $ = h.$, api = h.api, esc = h.esc, Slider = h.Slider, throttle = h.throttle, T = h.tx;
  // the text in the current language, with a name or a number put in
  function X(s, v) { return T(s).replace(/%[sd]/, function () { return v; }); }
  var R = null, sel = '', slot = 'c1', sigDevs = '', sigProfs = '', sigGames = '', rows = [], restarting = false;
  // The app's last state, and what the user changed since (kept on top of it for a second: states sent
  // before the change arrive after it): looks by device ('' - all) and the rest. queue - not sent yet.
  var last = null, looks = {}, rest = {}, mineT = 0, queue = {}, queueT = 0;
  var FX = [['static', 'Static'], ['gradient', 'Gradient'], ['breathe', 'Breathe'], ['heartbeat', 'Heartbeat'], ['fade', 'Fade'], ['wave', 'Wave'], ['wipe', 'Wipe'], ['chase', 'Chase'], ['comet', 'Comet'],
    ['scanner', 'Scanner'], ['twinkle', 'Twinkle'], ['fire', 'Fire'], ['aurora', 'Aurora'], ['ocean', 'Ocean'], ['cycle', 'Color cycle'], ['rainbow', 'Rainbow'], ['off', 'Dark'],
    ['pulse', 'Pulse'], ['meter', 'Meter'], ['spectrum', 'Spectrum'], ['party', 'Party'], ['screen', 'Screen']];
  // effects with a second colour, and those with colours of their own
  var TWO = /^(gradient|fade|wave|wipe|chase|meter)$/, NONE = /^(fire|aurora|ocean|cycle|rainbow|off|spectrum|party|screen)$/, HEARS = /^(pulse|meter|spectrum|party|screen)$/;
  var SW = ['#FF0000', '#FF5A00', '#FFC800', '#00FF00', '#00FFC8', '#00A0FF', '#3000FF', '#8A2BFF', '#FF00C8', '#FFFFFF'];
  var KIND = { 0: 'Motherboard', 1: 'Memory', 2: 'Graphics card', 3: 'Cooler', 4: 'LED strip', 5: 'Keyboard', 6: 'Mouse', 7: 'Mouse mat', 8: 'Headset', 9: 'Headset stand', 10: 'Gamepad', 11: 'Light', 12: 'Speaker', 13: 'Virtual', 14: 'Drive', 15: 'Case', 16: 'Microphone', 17: 'Accessory', 18: 'Keypad', 19: 'Laptop', 20: 'Monitor' };

  function send(o) { return api('/api/rgb', o); }
  function on(id, v) { $(id).setAttribute('aria-checked', v ? 'true' : 'false'); }
  function hide(id, v) { $(id).classList.toggle('hide', !!v); }
  function press(id, v) { $(id).querySelectorAll('button').forEach(function (b) { b.setAttribute('aria-pressed', String(b.dataset.v === v)); }); }

  // ---------- colours: hue 0..360, strength and brightness 0..100 ----------
  function toHex(hue, sat, val) {
    return '#' + [5, 3, 1].map(function (n) {
      var k = (n + hue / 60) % 6, v = 1 - sat / 100 * Math.max(0, Math.min(k, 4 - k, 1));
      return ('0' + Math.round(v * 255 * val / 100).toString(16)).slice(-2);
    }).join('').toUpperCase();
  }
  function fromHex(hex) {
    var c = [1, 3, 5].map(function (i) { return parseInt(hex.substr(i, 2), 16); });
    var mx = Math.max.apply(0, c), d = mx - Math.min.apply(0, c), hue = 0;
    if (d) hue = mx === c[0] ? (c[1] - c[2]) / d : mx === c[1] ? (c[2] - c[0]) / d + 2 : (c[0] - c[1]) / d + 4;
    return { h: Math.round((hue * 60 + 360) % 360), s: mx ? Math.round(d / mx * 100) : 0, v: Math.round(mx / 2.55) };
  }
  // the same but for rounding
  function near(a, b) { return [1, 3, 5].every(function (i) { return Math.abs(parseInt(a.substr(i, 2), 16) - parseInt(b.substr(i, 2), 16)) < 3; }); }
  // a full colour at a brightness
  function dimmed(hex, val) {
    return '#' + [1, 3, 5].map(function (i) { return ('0' + Math.round(parseInt(hex.substr(i, 2), 16) * val / 100).toString(16)).slice(-2); }).join('').toUpperCase();
  }

  function dev() { return R.devs.filter(function (d) { return d.key === sel; })[0]; }
  function look() { var d = !R.sync && dev(); return d ? d.look : R.all; }
  function mine(force) {
    clearTimeout(mineT);
    mineT = setTimeout(function () { looks = {}; rest = {}; merge(); }, 1000);
    merge(force);
  }
  function merge(force) {
    R = Object.assign(JSON.parse(JSON.stringify(last)), rest);
    Object.assign(R.all, looks['']);
    R.devs.forEach(function (d) { Object.assign(d.look, looks[R.sync ? '' : d.key]); });
    draw(force);
  }
  function flush() {
    clearTimeout(queueT); queueT = 0;
    var q = queue; queue = {};
    Object.keys(q).forEach(function (k) { send(Object.assign({ dev: k }, q[k])); });
  }
  function change(o, force) {
    var k = R.sync ? '' : sel;
    looks[k] = Object.assign(looks[k] || {}, o);
    queue[k] = Object.assign(queue[k] || {}, o);
    rest.on = true;
    if (!queueT) queueT = setTimeout(flush, 50);
    mine(force);
  }
  function setRest(o, force) { flush(); Object.assign(rest, o); mine(force); send(o); }
  function setColor(hex, force) { var o = {}; o[slot] = hex; change(o, force); }

  var hue = Slider($('rgbHue'), { min: 0, max: 359, step: 1, key: 5, wheel: 5, cls: 'hue', onInput: recolor });
  var sat = Slider($('rgbSat'), { min: 0, max: 100, step: 1, key: 5, wheel: 5, cls: 'hue', onInput: recolor });
  var val = Slider($('rgbVal'), { min: 0, max: 100, step: 1, key: 5, wheel: 5, cls: 'hue', onInput: recolor });
  hue.track.style.background = 'linear-gradient(90deg,#f00,#ff0,#0f0,#0ff,#00f,#f0f,#f00)';
  function recolor() { setColor(toHex(hue.get(), sat.get(), val.get())); }
  var speed = Slider($('rgbSpeed'), { min: 1, max: 100, step: 1, key: 5, wheel: 5, onInput: function (v) { change({ speed: v }); } });
  var sendBri = throttle(function (v) { setRest({ brightness: v }); }, 50);
  var bri = Slider($('rgbBri'), { min: 0, max: 100, step: 1, key: 5, wheel: 5, onInput: function (v) { $('rgbBriV').textContent = v + '%'; sendBri(v); } });

  // those that follow sound and the screen have a row of their own
  [false, true].forEach(function (snd) { $(snd ? 'rgbFxSnd' : 'rgbFx').innerHTML = FX.filter(function (f) { return HEARS.test(f[0]) === snd; }).map(function (f) { return '<button class="chip" data-v="' + f[0] + '">' + esc(T(f[1])) + '</button>'; }).join('');
    $(snd ? 'rgbFxSnd' : 'rgbFx').querySelectorAll('button').forEach(function (b) { b.onclick = function () { change({ fx: b.dataset.v }); }; });
  });
  $('rgbSw').innerHTML = SW.map(function (c) { return '<button class="rgbsw" data-v="' + c + '" aria-label="' + c + '" title="' + c + '" style="background:' + c + '"></button>'; }).join('');
  $('rgbSw').querySelectorAll('button').forEach(function (b) { b.onclick = function () { setColor(dimmed(b.dataset.v, val.get() || 100), true); }; }); // keeps the brightness
  $('rgbSlot').querySelectorAll('button').forEach(function (b) { b.onclick = function () { slot = b.dataset.v; draw(true); }; });
  $('rgbOn').onclick = function () { setRest({ on: !R.on }); };
  $('swRgbSleep').onclick = function () { setRest({ sleep: !R.sleep }); };
  $('rgbSync').querySelectorAll('button').forEach(function (b) { b.onclick = function () { setRest({ sync: b.dataset.v === 'all' }, true); }; });
  $('rgbHex').addEventListener('keydown', function (e) {
    if (e.key === 'Enter') hexOk(); else if (e.key === 'Escape') { e.stopPropagation(); this.value = (look()[slot] || '').toUpperCase(); this.blur(); }
  });
  $('rgbHex').addEventListener('change', hexOk);
  function hexOk() {
    var m = $('rgbHex').value.trim().match(/^#?([0-9a-f]{6})$/i);
    if (m) setColor('#' + m[1].toUpperCase(), true);
  }
  $('rgbAuraBtn').onclick = function () { this.disabled = true; send({ aura: 'stop' }); var b = this; setTimeout(function () { b.disabled = false; }, 4000); };
  $('rgbAuraBack').onclick = function () { send({ aura: 'start' }); };
  $('rgbNewBtn').onclick = function () { api('/api/open', { url: 'https://github.com/pfchrono/WeyrdRGB/issues/new?template=device.yml' }); };
  function saveProfile() { var i = $('rgbProfName'); if (i.value.trim()) { flush(); send({ profile: 'save', name: i.value }); i.value = ''; } }
  $('rgbProfSave').onclick = saveProfile;
  $('rgbProfName').addEventListener('keydown', function (e) { if (e.key === 'Enter') saveProfile(); });
  $('swAudio').onclick = function () {
    var b = this, want = b.getAttribute('aria-checked') !== 'true';
    restarting = true; b.disabled = true;
    $('audioSub').textContent = T('Restarting…');
    function failed(r) {
      if (r && !r.err) return;
      restarting = false; b.disabled = false;
      $('audioSub').textContent = T('WeyrdRGB could not restart. Quit it from the tray and start it again.');
    }
    api('/api/cfg', { audio: want }).then(function () { return api('/api/restart', {}); }).then(failed, function () { failed(); });
  };

  // our light service, for lights only administrators reach
  var svcOpen = false;
  $('svcBtn').onclick = function () {
    if (!R.installed && R.service !== 'on') { api('/api/open', { url: 'https://github.com/pfchrono/WeyrdRGB/releases/latest' }); return; }
    if (R.service === 'on') send({ service: 'remove' });
    else if (R.service === 'old' || R.service === 'stopped') send({ service: 'install' });
    else { svcOpen = !svcOpen; drawService(); }
  };
  $('svcInstall').onclick = function () { svcOpen = false; send({ service: 'install' }); };
  function drawService() {
    var v = R.service, port = !R.installed && v !== 'on' && v !== 'busy', ask = !port && (v === 'missing' || v === 'failed');
    if (!ask) svcOpen = false;
    hide('svcRow', !v); hide('svcBtn', v === 'busy'); hide('svcBox', !svcOpen);
    $('svcSub').textContent = port && v ? T('Their light service comes with the installed version, not with this portable copy') : { missing: T('FireCuda drives and Corsair memory need a small service'), on: T('Light service is running'), old: T('The light service is from another version'), stopped: T('The light service is stopped'), busy: T('Working. Windows may ask for permission…'),
      failed: T('The service was not installed. Try again.') }[v] || '';
    $('svcBtn').textContent = port ? T('Get installer') : v === 'on' ? T('Remove') : v === 'old' ? T('Update') : v === 'stopped' ? T('Start') : T('Set up');
    if (ask) $('svcBtn').setAttribute('aria-expanded', String(svcOpen)); else $('svcBtn').removeAttribute('aria-expanded');
  }

  // the driver for memory lights: offered while it is missing and no memory was found without it
  var memOpen = false;
  $('memBtn').onclick = function () { memOpen = !memOpen; drawMemory(); };
  $('memInstall').onclick = function () { memOpen = false; send({ memory: 'install' }); };
  $('memSite').onclick = function () { api('/api/open', { url: 'https://pawnio.eu/' }); };
  function drawMemory() {
    var m = R.memory, ask = m === 'missing' || m === 'failed';
    var found = R.devs.some(function (d) { return d.kind === 1; });
    var off = found || R.service !== 'on';
    hide('memRow', !m || m === 'missing' && off);
    if (!ask || off) memOpen = false;
    hide('memBtn', !ask || off); hide('memBox', !memOpen);
    $('memBtn').setAttribute('aria-expanded', String(memOpen));
    $('memSub').textContent = { missing: T('RGB memory needs a small driver'), busy: T('Installing. Windows may ask for permission…'),
      failed: T('The driver was not installed. Try again, or get it from its website.') }[m] || '';
  }

  // Razer's library for games: offered while it is all that is missing
  var razOpen = false, razWas = '';
  $('razBtn').onclick = function () { razOpen = !razOpen; drawLibrary(); };
  $('razGet').onclick = function () { razOpen = false; send({ library: 'install' }); };
  $('razSvcBtn').onclick = function () { send({ razer: R.razer === 'stopped' ? 'start' : 'stop' }); };
  $('razTerms').onclick = function () { api('/api/open', { url: 'https://www.razer.com/legal/razer-end-user-license-agreement' }); };
  $('razSite').onclick = function () { api('/api/open', { url: 'https://www.razer.com/synapse-4' }); };
  // games that tell how the player is doing, if they are on this PC
  var FEED = { cs2: 'Health in the color of your team, the planted bomb, flashbangs and fire', dota2: 'Health, mana and death. Needs a launch option in Steam:' }, feedSig = '';
  function drawFeeds() {
    var all = R.games.live ? R.feeds || [] : [], taken = R.feeds_taken, sig = JSON.stringify([all, taken]);
    if (sig === feedSig) return;
    feedSig = sig;
    $('rgbFeeds').textContent = '';
    all.forEach(function (g) {
      var row = document.createElement('div'), text = document.createElement('div'), name = document.createElement('div'), sub = document.createElement('div'), b = document.createElement('button');
      row.className = 'row'; text.className = 'grow'; sub.className = 'sub'; b.className = 'chip';
      name.textContent = g.name;
      sub.textContent = taken ? T('Another program holds port 47913, so this game is not heard') : g.failed ? T('The file in the game’s folder could not be changed. Try again.') : T(FEED[g.id]);
      if (!taken && !g.failed && g.id === 'dota2') {
        var opt = document.createElement('span'); // in one piece, to be copied
        opt.style.cssText = 'white-space:nowrap;user-select:text'; opt.textContent = '-gamestateintegration'; sub.append(' ', opt);
      }
      if (!taken && !g.failed && g.on) sub.append('. ' + T('Restart the game if it is running'));
      b.textContent = g.on ? T('Disconnect') : T('Connect');
      b.setAttribute('aria-label', b.textContent + ' ' + g.name);
      b.onclick = function () { b.disabled = true; send({ feed: g.id, feed_on: !g.on }); setTimeout(function () { b.disabled = false; }, 4000); };
      text.append(name, sub); row.append(text, b); $('rgbFeeds').append(row);
    });
  }
  function drawLibrary() {
    var busy = R.library === 'busy', ask = R.games.live && R.native_missing === 'library';
    if (!ask || busy) razOpen = false;
    // with the other way to get it in sight
    else if (R.library === 'unreachable' && razWas !== 'unreachable') razOpen = true;
    razWas = R.library;
    hide('razRow', !ask && !busy); hide('razBtn', busy); hide('razBox', !razOpen);
    hide('razSite', R.library !== 'unreachable');
    $('razBtn').setAttribute('aria-expanded', String(razOpen));
    var rz = R.razer;
    hide('razSvc', !rz || !(R.games.live || rz === 'stopped')); hide('razSvcBtn', rz === 'busy');
    $('razSvcBtn').textContent = rz === 'stopped' ? T('Resume') : T('Pause');
    $('razSvcSub').textContent = { busy: T('Just a moment. Windows may ask for permission…'), failed: T('They could not be paused. Try again.'),
      stopped: R.games.live ? T('Paused. Games with Razer’s library speak to WeyrdRGB') : T('Paused') }[rz] || T('Running: games with Razer’s library speak to them, not to WeyrdRGB. Razer Synapse needs them for its lights');
    $('razSub').textContent = { busy: T('Running Razer’s installer. Windows may ask for permission…'),
      unreachable: T('It could not be downloaded from Razer. Try again later, or install Razer Synapse, which brings it too.'),
      failed: T('Razer’s installer did not finish. Try again.') }[R.library] || T('RzChromaSDK64.dll is not on this PC');
  }

  $('arcBtn').onclick = function () { this.disabled = true; api('/api/apo', { op: 'takeover' }); };
  function drawArcmix(s) {
    var m = s.apoMod, n = m.arcmix, busy = m.busy === 'takeover';
    hide('arcBox', !(n || busy));
    $('arcText').textContent = busy ? T('Replacing the module. Sound stops for a few seconds…') :
      X('Arcmix\'s sound module is still on some outputs (%d), so its equalizer adds to yours.', n) + ' ' +
      (s.arcmix ? T('Quit Arcmix first.') : !s.audioOn ? T('Turn on audio features to replace it.') : T('Replacing it stops sound for a few seconds. The old settings are backed up.'));
    $('arcBtn').disabled = busy || !!m.busy || s.arcmix || !s.audioOn;
  }

  // a small picture of a look
  function paint(l) {
    if (!R.on) return 'background:var(--tr)';
    var bg = { off: '#000', rainbow: 'linear-gradient(90deg,#f00,#ff0,#0f0,#0ff,#00f,#f0f)', cycle: 'conic-gradient(#f00,#ff0,#0f0,#0ff,#00f,#f0f,#f00)', fire: 'linear-gradient(0deg,#ff9000,#ff2000,#300)', aurora: 'linear-gradient(120deg,#0f6,#0af,#80f)', ocean: 'linear-gradient(180deg,#00dcc8,#0014a0)', breathe: 'radial-gradient(' + l.c1 + ',#000)' };
    bg.heartbeat = bg.twinkle = bg.pulse = bg.breathe; bg.spectrum = bg.rainbow; bg.party = bg.cycle; bg.screen = 'linear-gradient(135deg,#0af,#f0a 50%,#fc0)'; bg.comet = bg.scanner = 'linear-gradient(90deg,#000,' + l.c1 + ')';
    if (TWO.test(l.fx)) return 'background:linear-gradient(90deg,' + l.c1 + ',' + l.c2 + ')';
    return 'background:' + (bg[l.fx] || l.c1);
  }

  // built when the devices change, otherwise updated in place: focus stays where it is
  function drawDevs() {
    var sig = JSON.stringify(R.devs.map(function (d) { return [d.key, d.kind, d.zones.map(function (z) { return [z.i, z.name, z.max]; })]; }));
    if (sig !== sigDevs) { sigDevs = sig; buildDevs(); }
    R.devs.forEach(function (d, i) {
      var r = rows[i];
      r.b.setAttribute('aria-pressed', String(!R.sync && d.key === sel));
      r.dot.style.cssText = paint(d.look);
      r.sub.textContent = T(KIND[d.kind] || 'Device') + ' · ' + d.leds + ' LEDs' + (d.own ? d.seen ? '' : ' · ' + T('not tried yet') : ' · ' + T('through OpenRGB'));
      d.zones.forEach(function (z, k) { if (document.activeElement !== r.nums[k]) r.nums[k].value = z.leds; });
    });
  }
  function buildDevs() {
    var box = $('rgbDevs');
    box.innerHTML = R.devs.map(function (d) {
      return '<button class="row rgbdev"><i class="rgbdot"></i><div class="grow"><div class="rgbnm">' + esc(d.key) + '</div><div class="sub"></div></div></button>' +
        d.zones.map(function (z) {
          return '<div class="row rgbzone"><div class="grow"><div>' + esc(named(z.name)) + '</div><div class="sub">' + T('LEDs on this header. Raise it until a rainbow fills the fan.') + '</div></div>' +
            '<input class="tin rgbnum" type="number" min="0" max="' + z.max + '" aria-label="' + esc(X('LEDs on %s', named(z.name))) + '"></div>';
        }).join('');
    }).join('');
    var bs = box.querySelectorAll('.rgbdev'), ns = box.querySelectorAll('.rgbnum'), n = 0;
    rows = R.devs.map(function (d, i) {
      bs[i].onclick = function () { sel = d.key; slot = 'c1'; if (R.sync) setRest({ sync: false }, true); else draw(true); };
      return { b: bs[i], dot: bs[i].querySelector('.rgbdot'), sub: bs[i].querySelector('.sub'), nums: d.zones.map(function (z) {
        var el = ns[n++];
        el.onchange = function () {
          if (el.value === '') return;
          el.value = Math.max(0, Math.min(z.max, Math.round(+el.value) || 0));
          send({ zone: { dev: d.key, i: z.i, leds: +el.value } });
        };
        el.onkeydown = function (e) { if (e.key === 'Enter' || e.key === 'Escape') el.blur(); e.stopPropagation(); };
        return el;
      }) };
    });
  }

  // temperatures and fans: asked for only while this tab is on screen
  var senT = 0, senBusy = false, spun = {};
  // names with a number, such as “Fan 2”
  function named(s) { var m = s.match(/^(.*) (\d+)$/); return m && /^(Fan|Board sensor|Addressable RGB Header)$/.test(m[1]) ? X(m[1] + ' %d', m[2]) : T(s); }
  function senRow(name, val) { return '<div class="row"><div class="grow">' + esc(name) + '</div><b>' + val + '</b></div>'; }
  function drawSensors(o) {
    var b = o.board || {}, deg = function (t) { return Math.round(t) + ' °C'; }, turns = function (n) { return n ? X('%d rpm', Math.round(n)) : T('stopped'); };
    var h = (b.temps || []).map(function (t) { return senRow(named(t.name), deg(t.value)); });
    o.cards.forEach(function (c) { h.push(senRow(c.name, deg(c.temp))); if (c.rpm) spun['card ' + c.name] = 1; if (c.rpm !== null && spun['card ' + c.name]) h.push(senRow(X('%s fan', c.name), turns(c.rpm))); });
    // a fan that has never turned is an empty socket, or a card that does not measure it
    (b.fans || []).forEach(function (f) { if (f.value) spun[f.name] = 1; if (spun[f.name]) h.push(senRow(named(f.name), turns(f.value))); });
    var note = !o.board ? T('CPU, motherboard and case fans need the light service, see below.') : b.err ? X('Nothing from the motherboard: %s', b.err) : '';
    $('senList').innerHTML = h.join(''); $('senNote').textContent = note;
    hide('senNote', !note); hide('senCard', false);
  }
  function senSoon() {
    clearTimeout(senT); senT = 0;
    if (senBusy || document.hidden || $('rgb').classList.contains('off')) return;
    senBusy = true;
    var again = function () { senBusy = false; if (!senT) senT = setTimeout(senSoon, 2000); };
    api('/api/sensors').then(function (r) { return r.json(); }).then(drawSensors).then(again, again);
  }
  document.addEventListener('visibilitychange', senSoon);
  new MutationObserver(senSoon).observe($('rgb'), { attributes: true, attributeFilter: ['class'] });
  senSoon();

  // ---------- games ----------
  // what /api/rgb/apps offers: programs with a window now, games with ready-made colors, moods
  var offer = { running: [], known: [], moods: [] }, addOpen = false, triedAt = 0;
  function readGames(then) {
    api('/api/rgb/apps').then(function (r) { return r.json(); }).then(function (o) { offer = o; sigGames = ''; if (R) drawGames(); if (then) then(true); }, function () { if (then) then(false); });
  }
  function isKnown(app) { return offer.known.some(function (k) { return k.exe === app; }); }
  function gameList() { return R.games.list || []; }
  function setGame(app, look) { send({ game: { app: app, look: look } }); }

  function options(app, look) {
    var o = function (v, t) { return '<option value="' + esc(v) + '"' + (v === look ? ' selected' : '') + '>' + esc(t) + '</option>'; };
    // the names of the looks may not be here yet
    return (/^s:|^auto$/.test(look) && !offer.moods.length ? o(look, '…') : '') + o('', T('Keep my look')) + (app && isKnown(app) ? o('auto', T('Its own colors')) : '') +
      '<optgroup label="' + esc(T('Moods')) + '">' + offer.moods.map(function (m) { return o('s:' + m[0], T(m[1])); }).join('') + '</optgroup>' +
      (R.profiles.length ? '<optgroup label="' + esc(T('My profiles')) + '">' + R.profiles.map(function (n) { return o('p:' + n, n); }).join('') + '</optgroup>' : '');
  }

  // the look a game starts with in the list
  function addGame(app) { openAdd(false); setGame(app, isKnown(app) ? 'auto' : 's:shooter'); $('rgbGameAdd').focus(); }
  function drawAdd(ok) {
    $('rgbGameRun').innerHTML = (ok ? offer.running.filter(function (a) { return !gameList().some(function (g) { return g.app === a.exe; }); }).map(function (a) {
      return '<button class="chip" data-v="' + esc(a.exe) + '" title="' + esc(a.exe) + '">' + esc(a.name) + '</button>';
    }).join('') : '<span>' + T('The list could not be read.') + '</span>') + '<button class="chip acc" id="rgbGameRe">' + T('Refresh') + '</button>';
    $('rgbGameRun').querySelectorAll('[data-v]').forEach(function (b) { b.onclick = function () { addGame(b.dataset.v); }; });
    $('rgbGameRe').onclick = function () { openAdd(true); };
    $('rgbGameKnown').innerHTML = '<option value="">' + T('Or choose a known game…') + '</option>' + offer.known.filter(function (k) { return !gameList().some(function (g) { return g.app === k.exe; }); }).map(function (k) { return '<option value="' + esc(k.exe) + '">' + esc(k.name) + '</option>'; }).join('');
  }
  function openAdd(v) {
    addOpen = v;
    hide('rgbGameBox', !v); $('rgbGameAdd').setAttribute('aria-expanded', String(v));
    if (!v) return;
    $('rgbGameRun').textContent = T('Looking…');
    readGames(function (ok) { if (addOpen) drawAdd(ok); });
  }
  $('rgbGameAdd').onclick = function () { openAdd(!addOpen); };
  $('rgbGameKnownAdd').onclick = function () { var v = $('rgbGameKnown').value; if (v) addGame(v); };
  $('swRgbKnown').onclick = function () { send({ known: !R.games.known }); };
  $('swRgbLive').onclick = function () { send({ live: !R.games.live }); };
  $('rgbOther').onchange = function () { send({ other: this.value }); };

  function drawGames() {
    on('swRgbLive', R.games.live);
    $('rgbLiveSub').textContent = !R.games.live ? T('Those that send effects to SteelSeries GG or Razer Chroma')
      : R.native_missing === 'taken' && R.razer !== 'running' ? T('Another program stands in for Razer’s Chroma service: games that use it send their effects there')
      : R.native_missing === 'taken' ? T('Razer’s own Chroma service is running: games that use it send their effects there. Pause it below')
      : R.chroma_taken ? T('Another program holds the Razer Chroma port: some Chroma games are not heard')
      : R.native_missing === 'service' ? T('Games such as Warframe also need the light service: see Memory and drive lights below')
      : R.native_missing === 'library' ? T('Listening. Games such as Warframe also need a file from Razer: see below')
      : T('Listening for SteelSeries GG and Razer Chroma games');
    drawLibrary(); drawFeeds();
    hide('rgbPlaying', !R.playing && !R.live);
    if (R.live) $('rgbPlaying').textContent = X('“%s” sets the lights itself now. Your own look comes back when it stops, or as soon as you choose a color or effect yourself.', R.live);
    else if (R.playing) $('rgbPlaying').textContent = X('A game is running, so “%s” is on now. Your own look comes back when the game ends, or as soon as you choose a color or effect yourself. Save keeps your own look, not this one.', T(R.playing));
    if (!offer.moods.length && Date.now() - triedAt > 5000) { triedAt = Date.now(); readGames(); }
    var sig = JSON.stringify([R.games, R.profiles]);
    if (sig === sigGames) return;
    sigGames = sig;
    on('swRgbKnown', R.games.known);
    if (offer.known.length) $('rgbKnownSub').textContent = X('Known games with colors that suit them: %d', offer.known.length);
    $('rgbOther').innerHTML = options('', R.games.other || '');
    var box = $('rgbGameList'), act = document.activeElement, was = box.contains(act) ? act.dataset.app : '';
    box.innerHTML = gameList().map(function (g) {
      var n = esc(g.name), a = ' data-app="' + esc(g.app) + '"';
      return '<div class="row rgbprof"><div class="grow"><div class="rgbnm" title="' + esc(g.app) + '">' + n + '</div></div><select class="sel"' + a + ' aria-label="' + esc(X('Look for %s', g.name)) + '">' + options(g.app, g.look) + '</select>' +
        '<button class="chip"' + a + ' aria-label="' + esc(X('Remove %s', g.name)) + '" title="' + esc(T('Remove')) + '">×</button></div>';
    }).join('');
    box.querySelectorAll('select').forEach(function (s) { s.onchange = function () { setGame(s.dataset.app, s.value); }; if (s.dataset.app === was) s.focus(); });
    box.querySelectorAll('button').forEach(function (b) { b.onclick = function () { send({ game: { app: b.dataset.app, remove: true } }); $('rgbGameAdd').focus(); }; });
  }

  function drawProfiles() {
    var sig = JSON.stringify(R.profiles);
    if (sig === sigProfs) return;
    sigProfs = sig;
    var box = $('rgbProfs'), focused = box.contains(document.activeElement);
    box.innerHTML = R.profiles.map(function (p, i) {
      var n = esc(p);
      return '<div class="row rgbprof"><div class="grow"><div class="rgbnm">' + n + '</div></div><button class="chip" data-i="' + i + '" data-op="load" aria-label="' + esc(X('Use %s', p)) + '">' + T('Use') + '</button>' +
        '<button class="chip" data-i="' + i + '" data-op="delete" aria-label="' + esc(X('Delete %s', p)) + '" title="' + esc(T('Delete')) + '">×</button></div>';
    }).join('');
    box.classList.toggle('hide', !R.profiles.length);
    box.querySelectorAll('button').forEach(function (b) { b.onclick = function () {
      var name = R.profiles[b.dataset.i];
      // the profile's values come from the app: nothing changed here stays on top
      flush(); clearTimeout(mineT); looks = {}; rest = {}; slot = 'c1';
      send({ profile: b.dataset.op, name: name });
    }; });
    if (focused) $('rgbProfName').focus();
  }

  // force: the user chose another colour or device — the sliders jump there even right after a drag
  function draw(force) {
    if (!R.sync && !dev() && R.devs.length) sel = R.devs[0].key;
    var l = look();
    if (!TWO.test(l.fx)) slot = 'c1';
    var colored = !NONE.test(l.fx), c = l[slot] || l.c1;
    on('rgbOn', R.on); on('swRgbSleep', R.sleep);
    $('rgbInfo').textContent = !R.devs.length ? T('Looking for lights…') : R.on ? X('Devices under control: %d', R.devs.length) : T('Off: WeyrdRGB leaves your lights alone');
    hide('rgbFree', !(R.connected && R.devs.length && R.devs.every(function (d) { return d.own; })));
    hide('rgbErr', R.connected || !R.err || R.devs.length);
    hide('rgbAura', R.aura !== 'running'); hide('rgbAuraOff', R.aura !== 'stopped');
    bri.set(R.brightness); if (!bri.busy()) $('rgbBriV').textContent = R.brightness + '%';
    press('rgbSync', R.sync ? 'all' : 'dev');
    $('rgbFor').textContent = R.sync ? T('All devices') : (sel || T('Device'));
    press('rgbFx', l.fx); press('rgbFxSnd', l.fx); hide('rgbHears', !HEARS.test(l.fx));
    $('rgbHears').textContent = l.fx === 'screen' ? T('Copies the colors of the main screen, left to right. No picture is kept.') : T('Follows what this PC plays, never the microphone. Nothing is recorded.'); press('rgbSlot', slot); 
    hide('rgbColor', !colored); hide('rgbSlot', !TWO.test(l.fx));
    hide('rgbSpeedBox', /^(static|gradient|off)$/.test(l.fx) || HEARS.test(l.fx));
    // the sliders keep their own values while these still make this colour (a weak colour has no exact hue)
    if (force || c.toUpperCase() !== toHex(hue.get(), sat.get(), val.get())) {
      var v = fromHex(c);
      if (v.s) hue.set(v.h, force);
      if (v.v) sat.set(v.s, force); // black has neither
      val.set(v.v, force);
    }
    press('rgbSw', val.get() ? SW.filter(function (x) { return near(dimmed(x, val.get()), c); })[0] : '');
    $('rgbValV').textContent = val.get() + '%';
    speed.set(l.speed, force);
    sat.track.style.background = 'linear-gradient(90deg,#fff,' + toHex(hue.get(), 100, 100) + ')';
    val.track.style.background = 'linear-gradient(90deg,#000,' + toHex(hue.get(), sat.get(), 100) + ')';
    if (document.activeElement !== $('rgbHex')) $('rgbHex').value = c.toUpperCase();
    hide('rgbNew', !R.devs.some(function (d) { return d.own && !d.seen; }));
    drawDevs(); drawProfiles(); drawGames(); drawService(); drawMemory();
  }

  return function (s) {
    last = s.rgb;
    drawArcmix(s);
    if (!restarting) {
      on('swAudio', s.audioOn);
      $('swAudio').disabled = s.arcmix && !s.audioOn;
      $('audioSub').textContent = s.arcmix ? T('Arcmix is running and owns your headset. Quit it before turning this on.') : T('Mixer, equalizer, microphone and headset settings. WeyrdRGB restarts to apply it.');
    }
    merge();
  };
};
