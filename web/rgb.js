// The RGB tab: looks for every light found on this PC (/api/rgb, state.rgb).
window.RgbTab = function (h) {
  var $ = h.$, api = h.api, esc = h.esc, Slider = h.Slider, throttle = h.throttle;
  var R = null, sel = '', slot = 'c1', sigDevs = '', sigProfs = '', rows = [], restarting = false;
  // The app's last state, and what the user changed since (kept on top of it for a second: states sent
  // before the change arrive after it): looks by device ('' - all) and the rest. queue - not sent yet.
  var last = null, looks = {}, rest = {}, mineT = 0, queue = {}, queueT = 0;
  var FX = [['static', 'Static'], ['breathe', 'Breathe'], ['fade', 'Fade'], ['cycle', 'Color cycle'], ['rainbow', 'Rainbow'], ['off', 'Dark']];
  var SW = ['#FF0000', '#FF5A00', '#FFC800', '#00FF00', '#00FFC8', '#00A0FF', '#3000FF', '#8A2BFF', '#FF00C8', '#FFFFFF'];
  var KIND = { 0: 'Motherboard', 1: 'Memory', 2: 'Graphics card', 3: 'Cooler', 4: 'LED strip', 5: 'Keyboard', 6: 'Mouse', 7: 'Mouse mat', 8: 'Headset', 9: 'Headset stand', 10: 'Gamepad', 11: 'Light', 12: 'Speaker', 13: 'Virtual', 14: 'Drive', 15: 'Case' };

  function send(o) { return api('/api/rgb', o); }
  function on(id, v) { $(id).setAttribute('aria-checked', v ? 'true' : 'false'); }
  function hide(id, v) { $(id).classList.toggle('hide', !!v); }
  function press(id, v) { $(id).querySelectorAll('button').forEach(function (b) { b.setAttribute('aria-pressed', String(b.dataset.v === v)); }); }

  // ---------- colours: hue 0..360 and strength 0..100 at full brightness ----------
  function toHex(hue, sat) {
    return '#' + [5, 3, 1].map(function (n) {
      var k = (n + hue / 60) % 6, v = 1 - sat / 100 * Math.max(0, Math.min(k, 4 - k, 1));
      return ('0' + Math.round(v * 255).toString(16)).slice(-2);
    }).join('').toUpperCase();
  }
  function fromHex(hex) {
    var c = [1, 3, 5].map(function (i) { return parseInt(hex.substr(i, 2), 16); });
    var mx = Math.max.apply(0, c), d = mx - Math.min.apply(0, c), hue = 0;
    if (d) hue = mx === c[0] ? (c[1] - c[2]) / d : mx === c[1] ? (c[2] - c[0]) / d + 2 : (c[0] - c[1]) / d + 4;
    return { h: Math.round((hue * 60 + 360) % 360), s: mx ? Math.round(d / mx * 100) : 0 };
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
  hue.track.style.background = 'linear-gradient(90deg,#f00,#ff0,#0f0,#0ff,#00f,#f0f,#f00)';
  function recolor() { setColor(toHex(hue.get(), sat.get())); }
  var speed = Slider($('rgbSpeed'), { min: 1, max: 100, step: 1, key: 5, wheel: 5, onInput: function (v) { change({ speed: v }); } });
  var sendBri = throttle(function (v) { setRest({ brightness: v }); }, 50);
  var bri = Slider($('rgbBri'), { min: 0, max: 100, step: 1, key: 5, wheel: 5, onInput: function (v) { $('rgbBriV').textContent = v + '%'; sendBri(v); } });

  $('rgbFx').innerHTML = FX.map(function (f) { return '<button class="chip" data-v="' + f[0] + '">' + f[1] + '</button>'; }).join('');
  $('rgbFx').querySelectorAll('button').forEach(function (b) { b.onclick = function () { change({ fx: b.dataset.v }); }; });
  $('rgbSw').innerHTML = SW.map(function (c) { return '<button class="rgbsw" data-v="' + c + '" aria-label="' + c + '" title="' + c + '" style="background:' + c + '"></button>'; }).join('');
  $('rgbSw').querySelectorAll('button').forEach(function (b) { b.onclick = function () { setColor(b.dataset.v, true); }; });
  $('rgbSlot').querySelectorAll('button').forEach(function (b) { b.onclick = function () { slot = b.dataset.v; draw(true); }; });
  $('rgbOn').onclick = function () { setRest({ on: !R.on }); };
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
  function saveProfile() { var i = $('rgbProfName'); if (i.value.trim()) { flush(); send({ profile: 'save', name: i.value }); i.value = ''; } }
  $('rgbProfSave').onclick = saveProfile;
  $('rgbProfName').addEventListener('keydown', function (e) { if (e.key === 'Enter') saveProfile(); });
  $('swAudio').onclick = function () {
    var b = this, want = b.getAttribute('aria-checked') !== 'true';
    restarting = true; b.disabled = true;
    $('audioSub').textContent = 'Restarting…';
    function failed(r) {
      if (r && !r.err) return;
      restarting = false; b.disabled = false;
      $('audioSub').textContent = 'WeyrdRGB could not restart. Quit it from the tray and start it again.';
    }
    api('/api/cfg', { audio: want }).then(function () { return api('/api/restart', {}); }).then(failed, function () { failed(); });
  };

  // a small picture of a look
  function paint(l) {
    if (!R.on) return 'background:var(--tr)';
    var bg = { off: '#000', rainbow: 'linear-gradient(90deg,#f00,#ff0,#0f0,#0ff,#00f,#f0f)', cycle: 'conic-gradient(#f00,#ff0,#0f0,#0ff,#00f,#f0f,#f00)', fade: 'linear-gradient(90deg,' + l.c1 + ',' + l.c2 + ')', breathe: 'radial-gradient(' + l.c1 + ',#000)' };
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
      r.sub.textContent = (KIND[d.kind] || 'Device') + ' · ' + d.leds + ' LEDs';
      d.zones.forEach(function (z, k) { if (document.activeElement !== r.nums[k]) r.nums[k].value = z.leds; });
    });
  }
  function buildDevs() {
    var box = $('rgbDevs');
    box.innerHTML = R.devs.map(function (d) {
      return '<button class="row rgbdev"><i class="rgbdot"></i><div class="grow"><div class="rgbnm">' + esc(d.key) + '</div><div class="sub"></div></div></button>' +
        d.zones.map(function (z) {
          return '<div class="row rgbzone"><div class="grow"><div>' + esc(z.name) + '</div><div class="sub">LEDs on this header. Raise it until a rainbow fills the fan.</div></div>' +
            '<input class="tin rgbnum" type="number" min="0" max="' + z.max + '" aria-label="LEDs on ' + esc(z.name) + '"></div>';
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

  function drawProfiles() {
    var sig = JSON.stringify(R.profiles);
    if (sig === sigProfs) return;
    sigProfs = sig;
    var box = $('rgbProfs'), focused = box.contains(document.activeElement);
    box.innerHTML = R.profiles.map(function (p, i) { return '<span class="chip rgbprof"><button data-i="' + i + '" data-op="load">' + esc(p) + '</button><button data-i="' + i + '" data-op="delete" aria-label="Delete ' + esc(p) + '" title="Delete">×</button></span>'; }).join('');
    box.classList.toggle('hide', !R.profiles.length);
    box.querySelectorAll('button').forEach(function (b) { b.onclick = function () {
      // the profile's values come from the app: nothing changed here stays on top
      flush(); clearTimeout(mineT); looks = {}; rest = {}; slot = 'c1';
      send({ profile: b.dataset.op, name: R.profiles[b.dataset.i] });
    }; });
    if (focused) $('rgbProfName').focus();
  }

  // force: the user chose another colour or device — the sliders jump there even right after a drag
  function draw(force) {
    if (!R.sync && !dev() && R.devs.length) sel = R.devs[0].key;
    var l = look();
    if (l.fx !== 'fade') slot = 'c1';
    var colored = /^(static|breathe|fade)$/.test(l.fx), c = l[slot] || l.c1;
    on('rgbOn', R.on);
    $('rgbInfo').textContent = !R.connected ? 'Looking for lights…' : R.on ? R.devs.length + ' devices under control' : 'Off: WeyrdRGB leaves your lights alone';
    hide('rgbErr', R.connected || !R.err);
    hide('rgbAura', R.aura !== 'running'); hide('rgbAuraOff', R.aura !== 'stopped');
    bri.set(R.brightness); if (!bri.busy()) $('rgbBriV').textContent = R.brightness + '%';
    press('rgbSync', R.sync ? 'all' : 'dev');
    $('rgbFor').textContent = R.sync ? 'All devices' : (sel || 'Device');
    press('rgbFx', l.fx); press('rgbSlot', slot); press('rgbSw', c.toUpperCase());
    hide('rgbColor', !colored); hide('rgbSlot', l.fx !== 'fade');
    hide('rgbSpeedBox', l.fx === 'static' || l.fx === 'off');
    // the sliders keep their own values while these still make this colour (a weak colour has no exact hue)
    if (force || c.toUpperCase() !== toHex(hue.get(), sat.get())) {
      var v = fromHex(c);
      if (v.s) hue.set(v.h, force);
      sat.set(v.s, force);
    }
    speed.set(l.speed, force);
    sat.track.style.background = 'linear-gradient(90deg,#fff,' + toHex(hue.get(), 100) + ')';
    if (document.activeElement !== $('rgbHex')) $('rgbHex').value = c.toUpperCase();
    drawDevs(); drawProfiles();
  }

  return function (s) {
    last = s.rgb;
    if (!restarting) {
      on('swAudio', s.audioOn);
      $('swAudio').disabled = s.arcmix && !s.audioOn;
      $('audioSub').textContent = s.arcmix ? 'Arcmix is running and owns your headset. Quit it before turning this on.' : 'Mixer, equalizer, microphone and headset settings. WeyrdRGB restarts to apply it.';
    }
    merge();
  };
};
