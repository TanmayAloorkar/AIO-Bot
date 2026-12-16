//! Stylesheet and script, taken from the approved mockup.

pub const CSS: &str = r##":root{
  --ground:#0c0a15; --g1:#0b0b16; --g2:#130c22;
  --panel:rgba(255,255,255,.03); --panel-2:rgba(255,255,255,.05); --inset:rgba(10,5,20,.85);
  --line:rgba(174,158,255,.16); --line-2:rgba(174,158,255,.30);
  --lav:#ae9eff; --lav-soft:rgba(174,158,255,.12); --pink:#ffc2e2; --red:#ff5577; --green:#7ee0a8; --amber:#ffcf7a;
  --text:#fff; --muted:rgba(255,255,255,.72); --faint:rgba(255,255,255,.6);
  --r:12px; --r-s:8px; --gap:16px;
  --font:"Atkinson Hyperlegible Mono",ui-monospace,monospace;
}
*{box-sizing:border-box}
html{background:#0c0a15}
body::before{content:"";position:fixed;inset:0;z-index:-2;pointer-events:none;background:linear-gradient(179deg,#03020a 0%,#181329 60%)}
body::after{content:"";position:fixed;inset:-25%;z-index:-2;pointer-events:none;background:radial-gradient(40% 35% at 25% 30%,rgba(174,158,255,.10),transparent 70%),radial-gradient(35% 30% at 75% 20%,rgba(255,194,226,.06),transparent 70%),radial-gradient(45% 40% at 60% 80%,rgba(91,108,255,.08),transparent 70%);animation:aurora 70s ease-in-out infinite alternate}
@keyframes aurora{from{transform:translate3d(-3%,-2%,0) rotate(0)}to{transform:translate3d(3%,2%,0) rotate(6deg)}}
html,body{margin:0;color:var(--text);font:14px/1.5 var(--font)}
#stars{position:fixed;inset:0;width:100%;height:100%;pointer-events:none;z-index:-1}
.cap{text-transform:uppercase;letter-spacing:.14em;font-size:11px;color:var(--faint)}
.lav{color:var(--lav)} .pink{color:var(--pink)}
button,input,select,textarea{font:inherit;color:inherit}
:focus-visible{outline:2px solid var(--lav);outline-offset:2px}


/* shell */
.shell{display:grid;grid-template-columns:232px 1fr;min-height:100vh}
.side{border-right:1px solid var(--line);padding:20px 14px;display:flex;flex-direction:column;gap:4px;background:rgba(10,5,20,.35)}
.brand{display:flex;align-items:center;gap:10px;padding:0 8px 18px}
.mark{width:30px;height:30px;border-radius:50%;display:grid;place-items:center;background:var(--lav-soft);border:1px solid var(--line-2);color:var(--lav);font-weight:700;box-shadow:0 0 15px rgba(174,158,255,.15)}
.brand .v{font-size:11px;color:var(--faint);letter-spacing:.1em}
.group{margin:16px 8px 6px}
.nav{display:flex;justify-content:space-between;align-items:center;padding:7px 10px;border-radius:var(--r-s);color:var(--muted);text-decoration:none;font-size:13px;cursor:pointer}
.nav:hover{background:var(--panel-2);color:#fff}
.nav.on{background:var(--lav-soft);color:#fff;box-shadow:inset 0 0 0 1px var(--line-2)}
.nav .n{font-size:11px;padding:1px 7px;border-radius:999px;background:rgba(255,85,119,.16);color:var(--red)}
.nav .soon{font-size:10px;color:var(--faint);letter-spacing:.1em}
.side .me{margin-top:auto;display:flex;align-items:center;gap:10px;padding:10px 8px;border-top:1px solid var(--line)}
.av{width:28px;height:28px;border-radius:50%;display:grid;place-items:center;font-size:12px;font-weight:700;flex:none}
.main{padding:0 32px 48px;min-width:0}
.top{height:60px;display:flex;align-items:center;justify-content:space-between;border-bottom:1px solid var(--line);margin:0 -32px 24px;padding:0 32px}
.crumb{color:var(--faint);font-size:12px;letter-spacing:.1em;text-transform:uppercase}
.crumb b{color:#fff;font-weight:500}
.switcher{display:flex;align-items:center;gap:10px;padding:6px 12px 6px 6px;border:1px solid var(--line);border-radius:999px;background:var(--panel)}
.dot{width:7px;height:7px;border-radius:50%;background:var(--green);box-shadow:0 0 8px var(--green)}
.title{display:flex;justify-content:space-between;align-items:flex-end;gap:16px;margin-bottom:20px}
h1{font-size:22px;font-weight:500;margin:0;letter-spacing:.02em}
.sub{color:var(--muted);margin:4px 0 0;font-size:13px}
.btn{height:36px;padding:0 16px;border-radius:999px;border:1px solid var(--line-2);background:var(--panel);cursor:pointer;letter-spacing:.06em;font-size:12px;text-transform:uppercase}
.btn:hover{border-color:var(--lav)}
.btn.pri{background:var(--lav);color:#120b24;border-color:var(--lav);font-weight:700;box-shadow:0 0 15px rgba(174,158,255,.25)}
.btn.ghost{border-color:transparent;background:transparent;color:var(--muted)}

.card{background:var(--panel);border:1px solid var(--line);border-radius:var(--r);padding:18px 20px}
.card h2{font-size:12px;font-weight:500;margin:0 0 12px;letter-spacing:.14em;text-transform:uppercase;color:var(--lav);display:flex;justify-content:space-between;align-items:center}
.card h2 span{color:var(--faint);letter-spacing:.06em;text-transform:none;font-size:12px}
.inset{background:var(--inset);border:1px solid var(--line);border-radius:var(--r-s);padding:12px 14px}
.grid{display:grid;gap:var(--gap)}
.num{font-variant-numeric:tabular-nums}

/* overview */
.ov{grid-template-columns:1fr 360px}
.kpis{display:grid;grid-template-columns:repeat(4,1fr);gap:0}
.kpi{padding:4px 18px;border-left:1px solid var(--line)}
.kpi:first-child{border-left:0;padding-left:0}
.kpi .v{font-size:24px;margin-top:2px}
.kpi .c{font-size:12px;color:var(--faint)}
.health li{display:grid;grid-template-columns:18px 1fr auto;gap:10px;align-items:start;padding:10px 0;border-top:1px solid var(--line);list-style:none}
.health li:first-child{border-top:0}
.health ul{margin:0;padding:0}
.sev{width:9px;height:9px;border-radius:50%;margin-top:6px}
.sev.bad{background:var(--red);box-shadow:0 0 8px var(--red)}
.sev.warn{background:var(--amber);box-shadow:0 0 8px var(--amber)}
.health .what{color:#fff} .health .why{color:var(--faint);font-size:12px}
.fix{font-size:12px;color:var(--lav);text-decoration:none;border:1px solid var(--line-2);border-radius:999px;padding:3px 10px;white-space:nowrap}
.bars{display:flex;align-items:flex-end;gap:6px;height:120px;padding-top:8px}
.bars i{flex:1;background:rgba(174,158,255,.28);border-radius:3px 3px 0 0;position:relative}
.bars i.today{background:var(--lav);box-shadow:0 0 10px rgba(174,158,255,.4)}
.axis{display:flex;justify-content:space-between;font-size:11px;color:var(--faint);margin-top:6px}
.feed li{list-style:none;display:grid;grid-template-columns:28px 1fr;gap:10px;padding:10px 0;border-top:1px solid var(--line)}
.feed li:first-child{border-top:0}
.feed ul{margin:0;padding:0}
.feed .t{font-size:12px;color:var(--faint)}
.bstat{display:grid;grid-template-columns:1fr 1fr;gap:8px}
.bstat .inset{display:flex;justify-content:space-between;font-size:12px}

/* settings */
.tabs{display:flex;gap:6px;border-bottom:1px solid var(--line);margin-bottom:20px}
.tab{padding:9px 14px;color:var(--muted);font-size:12px;letter-spacing:.1em;text-transform:uppercase;border-bottom:2px solid transparent;cursor:pointer}
.tab.on{color:#fff;border-bottom-color:var(--lav)}
.row{display:grid;grid-template-columns:300px 1fr;gap:24px;padding:22px 0;border-top:1px solid var(--line)}
.row:first-of-type{border-top:0;padding-top:0}
.row h3{font-size:14px;font-weight:500;margin:0 0 4px}
.row p{margin:0;color:var(--faint);font-size:12px}
label.f{display:block;font-size:12px;color:var(--muted);margin:0 0 6px}
.chips{display:flex;flex-wrap:wrap;gap:6px;padding:8px;border:1px solid var(--line-2);border-radius:var(--r-s);background:var(--inset);min-height:42px}
.chip{display:inline-flex;align-items:center;gap:6px;padding:3px 10px;border-radius:999px;font-size:12px;background:var(--panel-2);border:1px solid var(--line)}
.chip i{width:8px;height:8px;border-radius:50%}
.chip .x{color:var(--faint);cursor:pointer}
.add{color:var(--lav);font-size:12px;padding:3px 8px;cursor:pointer}
.sw{display:flex;justify-content:space-between;align-items:center;padding:12px 0;border-top:1px solid var(--line)}
.sw:first-child{border-top:0;padding-top:0}
.toggle{width:38px;height:22px;border-radius:999px;background:rgba(255,255,255,.12);position:relative;flex:none;border:1px solid var(--line-2);cursor:pointer}
.toggle::after{content:"";position:absolute;top:2px;left:2px;width:16px;height:16px;border-radius:50%;background:#fff;transition:transform .15s}
.toggle.on{background:var(--lav)} .toggle.on::after{transform:translateX(16px);background:#120b24}
table{width:100%;border-collapse:collapse}
.matrix{overflow-x:auto}
.matrix th,.matrix td{padding:9px 10px;border-top:1px solid var(--line);text-align:center;font-size:12px}
.matrix thead th{border-top:0;color:var(--faint);font-weight:400;letter-spacing:.08em;text-transform:uppercase;font-size:11px;white-space:nowrap}
.matrix th:first-child,.matrix td:first-child{text-align:left;padding-left:0}
.matrix tbody th{font-weight:400;color:#fff}
.matrix tbody th small{display:block;color:var(--faint);font-size:11px}
.cb{width:20px;height:20px;border-radius:5px;border:1px solid var(--line-2);display:inline-grid;place-items:center;cursor:pointer;background:var(--inset)}
.cb.on{background:var(--lav);border-color:var(--lav);color:#120b24;font-weight:700}
.cb.lock{background:transparent;border-style:dashed;color:var(--faint);cursor:not-allowed}
.cb.changed{box-shadow:0 0 0 2px var(--pink)}
.savebar{position:sticky;bottom:16px;margin-top:20px;display:flex;justify-content:space-between;align-items:center;padding:10px 12px 10px 18px;border-radius:999px;background:rgba(10,5,20,.95);border:1px solid var(--pink);box-shadow:0 20px 50px rgba(0,0,0,.8),0 0 24px rgba(255,194,226,.12)}
.legend{display:flex;gap:16px;font-size:11px;color:var(--faint);margin-top:10px;flex-wrap:wrap}
.legend span{display:inline-flex;align-items:center;gap:6px}

/* change log */
.log td,.log th{padding:12px 10px;border-top:1px solid var(--line);text-align:left;vertical-align:top;font-size:13px}
.log thead th{border-top:0;color:var(--faint);font-weight:400;font-size:11px;letter-spacing:.1em;text-transform:uppercase}
.log td:first-child,.log th:first-child{padding-left:0;white-space:nowrap;color:var(--faint)}
.was{color:var(--faint);text-decoration:line-through}
.now{color:#fff}
.src{font-size:11px;padding:2px 8px;border-radius:999px;border:1px solid var(--line);color:var(--muted);white-space:nowrap}
.src.web{border-color:var(--line-2);color:var(--lav)}

/* login */
.login{min-height:100vh;display:grid;place-items:center;padding:24px}
.lbox{width:min(440px,100%);text-align:left}
.lbox .card{padding:28px}
.lbox h1{font-size:24px;margin:14px 0 6px}
.lbox .discord{width:100%;height:48px;border-radius:999px;border:0;background:var(--lav);color:#120b24;font-weight:700;letter-spacing:.08em;text-transform:uppercase;cursor:pointer;box-shadow:0 0 20px rgba(174,158,255,.3);margin-top:22px}
.lbox ul{margin:16px 0 0;padding:0;list-style:none;font-size:12px;color:var(--muted)}
.lbox li{padding:6px 0;border-top:1px solid var(--line);display:flex;gap:8px}
.lbox li:first-child{border-top:0}
.signal{display:flex;gap:4px;margin-top:18px}
.signal i{flex:1;height:3px;border-radius:2px;background:rgba(174,158,255,.2)}
.signal i.on{background:var(--lav);box-shadow:0 0 6px var(--lav)}

@media (max-width:900px){
  .shell{grid-template-columns:1fr}
  .side{display:none}
  .ov,.ed{grid-template-columns:1fr}
  .row{grid-template-columns:1fr;gap:12px}
  .kpis{grid-template-columns:1fr 1fr;gap:12px}
  .kpi{border-left:0;padding:0}
  .main{padding:0 16px 40px}
  .top{margin:0 -16px 20px;padding:0 16px}
}
/* motion */
@keyframes rise{from{opacity:0;transform:translateY(10px)}}
@keyframes grow{from{transform:scaleY(.05)}}
@keyframes pop{from{opacity:0;transform:translateY(12px)}}
@keyframes pulse{50%{opacity:.4}}
@keyframes breathe{50%{box-shadow:0 0 22px rgba(174,158,255,.35)}}
.main>*{animation:rise .4s cubic-bezier(.2,.7,.2,1) backwards}
.main>*:nth-child(2){animation-delay:.04s}.main>*:nth-child(3){animation-delay:.08s}.main>*:nth-child(4){animation-delay:.12s}.main>*:nth-child(n+5){animation-delay:.16s}
.lbox{animation:rise .5s cubic-bezier(.2,.7,.2,1) backwards}
.bars i{transform-origin:bottom;animation:grow .7s cubic-bezier(.2,.7,.2,1) backwards}
.savebar:not(.hidden){animation:pop .25s cubic-bezier(.2,.7,.2,1)}
.dot{animation:pulse 2.4s ease-in-out infinite}
.mark{animation:breathe 4s ease-in-out infinite}
.nav,.btn,.tab,.chip,.fix,.card,.in,.switcher{transition:background-color .15s,border-color .15s,color .15s,box-shadow .15s,transform .15s}
.btn:active,.fix:active{transform:translateY(1px)}
.btn.pri:hover{box-shadow:0 0 22px rgba(174,158,255,.45)}
.card:hover{border-color:var(--line-2)}
.mnav[open] .nav{animation:rise .25s ease backwards}
@media (prefers-reduced-motion:reduce){*,*::before,*::after{transition:none!important;animation:none!important}}
/* app additions */
a{color:inherit}
.nav{display:flex}
form.inline{display:inline}
.mnav{display:none;margin:16px 0 0}
.mnav summary{display:inline-flex;align-items:center;min-height:40px;padding:0 16px;border-radius:999px;border:1px solid var(--line-2);background:var(--panel);cursor:pointer;font-size:13px;list-style:none}
.mnav summary::-webkit-details-marker{display:none}
.mnav[open] summary{border-color:var(--lav)}
.mnav .nav{padding:12px 8px;min-height:44px;align-items:center}
@media (max-width:900px){.mnav{display:block}}
.notice{margin:0 0 16px;padding:10px 14px;border-radius:var(--r-s);border:1px solid var(--line-2);background:var(--panel)}
.notice.err{border-color:var(--red);color:#fff}
.notice.ok{border-color:var(--green)}
.removed{text-decoration:line-through;color:var(--faint)}
.empty{color:var(--faint);font-size:13px}
select.in{appearance:none}
.cb input{position:absolute;opacity:0;width:20px;height:20px;margin:0;cursor:pointer}
.cb{position:relative}
.filters{display:flex;gap:10px;flex-wrap:wrap;align-items:end;margin-bottom:16px}
.filters .in{width:auto;min-width:160px}
.hidden{display:none}
.cb.on::after{content:"✓"}
.cb:focus-within{outline:2px solid var(--lav);outline-offset:2px}
input[type=checkbox]{accent-color:var(--lav)}
.chip input{margin:0}
.side .me .btn{height:auto;padding:4px 8px;white-space:nowrap}
.chip:has(input:checked){border-color:var(--lav);color:#fff}
label.sw{cursor:pointer}
label.sw input{width:20px;height:20px}
span.f{display:block;font-size:12px;color:var(--muted);margin:0 0 6px}
.matrix tbody th small .removed{display:inline}

.in{background:var(--inset);border:1px solid var(--line);border-radius:var(--r-s);padding:7px 10px;width:100%;max-width:420px;min-height:38px;font-size:14px}
.in:hover{border-color:rgba(174,158,255,.35)}
select.in{cursor:pointer;padding-right:34px;background-image:url('data:image/svg+xml,%3Csvg xmlns=%27http://www.w3.org/2000/svg%27 width=%2712%27 height=%278%27 fill=%27none%27 stroke=%27%23fff%27 stroke-opacity=%27.72%27 stroke-width=%271.6%27%3E%3Cpath d=%27M1 1.5l5 5 5-5%27/%3E%3C/svg%3E');background-repeat:no-repeat;background-position:right 12px center}
textarea.in{max-width:none;resize:vertical}
input.in[type=number]{width:96px}
.in:disabled{opacity:.6;cursor:not-allowed}
.numf{display:inline-flex;align-items:center;gap:8px;margin-right:12px}
.fld{margin-bottom:16px}
.fld .f{font-size:13px;font-weight:500;color:var(--text);margin-bottom:8px}
.row p{font-size:14px}
p.sum{margin-top:14px;padding:10px 12px;background:var(--lav-soft);border-radius:var(--r-s);font-size:13px;color:var(--text)}
.chip{min-height:32px;font-size:13px}
.add-pick{width:auto;max-width:220px;min-height:32px;padding:4px 10px;border-style:dashed;border-radius:999px;font-size:13px;color:var(--lav)}
.btn{min-height:36px}
.fgrid{display:grid;grid-template-columns:repeat(auto-fill,minmax(240px,1fr));column-gap:16px}
.fgrid .in{max-width:none}
.tabs{flex-wrap:nowrap;overflow-x:auto;scrollbar-width:none}
.tab{white-space:nowrap}
label.rm{display:inline-flex;align-items:center;cursor:pointer}
label.rm input{position:absolute;opacity:0;width:1px;height:1px}
label.rm .on,tr:has(label.rm input:checked) label.rm .off{display:none}
tr:has(label.rm input:checked) label.rm .on{display:inline}
tr:has(label.rm input:checked) td:not(:last-child){opacity:.45;text-decoration:line-through}
label.rm:focus-within{outline:2px solid var(--lav);outline-offset:2px}
.skip{position:absolute;left:-999px;top:8px}
.skip:focus{left:16px;z-index:9;background:var(--lav);color:#000;padding:8px 12px;border-radius:var(--r-s)}
.rules{display:flex;flex-direction:column;gap:2px}
.rules .cap{margin-top:12px}
.preview{border-left:3px solid var(--lav);white-space:pre-wrap}

.tscroll{overflow-x:auto}
.log td.num,.log th.num{text-align:right;font-variant-numeric:tabular-nums;padding-right:0}
.dc{background:#313338;border-radius:var(--r);padding:16px;font-family:"gg sans","Noto Sans",system-ui,sans-serif;font-size:15px;color:#dbdee1;max-width:520px}
.dc .msg{display:flex;gap:14px}.dc .bot{width:40px;height:40px;border-radius:50%;background:var(--lav);color:#111;display:grid;place-items:center;font-weight:700;flex:none}
.dc .who{font-weight:600;color:#fff}.dc .tag{background:#5865f2;color:#fff;font-size:11px;padding:1px 4px;border-radius:3px;margin-left:4px}
.dc .dt{margin-top:2px;line-height:1.4;overflow-wrap:anywhere}
.dc .emb{margin-top:4px;background:#2b2d31;border-left:4px solid var(--lav);border-radius:4px;padding:10px 14px 12px}
.dc .et{font-weight:700;color:#fff}.dc .ed{margin-top:6px;line-height:1.4;overflow-wrap:anywhere}.dc .efo{margin-top:10px;font-size:12px;color:#b5bac1}
.dc .btns{margin-top:8px}.dc .db{display:inline-block;background:#4e5058;color:#fff;border-radius:4px;padding:6px 14px;font-size:14px}
.dc .emb{position:relative}
.dc .ethumb{float:right;width:56px;height:56px;border-radius:50%;margin:0 0 8px 12px}
.dc .eimg{display:block;max-width:100%;max-height:220px;border-radius:4px;margin-top:10px}
.dc .eimg.ph{padding:28px 12px;text-align:center;background:#1e1f22;color:#b5bac1;font-size:12px}
/* tabs read as bold text, not underlined links */
a.tab{text-decoration:none}
.tab.on{font-weight:700;border-bottom-color:transparent}
/* the menu and the page scroll separately */
.shell{height:100vh;overflow:hidden}
.side,.main{height:100vh;overflow-y:auto;overscroll-behavior:contain;scrollbar-width:thin;scrollbar-color:var(--line-2) transparent}
@media (max-width:900px){.shell{height:auto;overflow:visible}.side,.main{height:auto;overflow:visible}}
"##;

pub const JS: &str = r##"// Night sky (decorative, behind the page): lavender stars that twinkle and drift with the pointer, a few pink four-point sparkles,
// faint threads that join the stars around the pointer into a little constellation, and an occasional pink comet.
const c = document.getElementById('stars');
if (c) {
  const x = c.getContext('2d');
  const calm = matchMedia('(prefers-reduced-motion: reduce)');
  let stars = [], w = 0, h = 0, last = 0, raf = 0, comet = null, next = 4000;
  let mx = -999, my = -999, ox = 0, oy = 0, tx = 0, ty = 0;
  const seed = () => {
    const d = Math.min(devicePixelRatio || 1, 2);
    w = innerWidth; h = innerHeight;
    c.width = w * d; c.height = h * d;
    x.setTransform(d, 0, 0, d, 0, 0);
    stars = Array.from({ length: Math.min(240, Math.round(w * h / 8000)) }, (_, i) => ({
      x: Math.random() * w, y: Math.random() * h,
      r: Math.random() * .7 + .4,
      d: Math.random() * .6 + .4,
      a: Math.random() * .5 + .35,
      f: Math.random() * 1.6 + .4,
      p: Math.random() * 6.28,
      glint: i < 7 ? 4 + Math.random() * 4 : 0,
      pink: i < 7 && i % 2 === 0,
    }));
  };
  addEventListener('pointermove', e => {
    mx = e.clientX; my = e.clientY;
    tx = (mx - w / 2) * .025; ty = (my - h / 2) * .025;
  }, { passive: true });
  document.addEventListener('pointerleave', () => { mx = my = -999; tx = ty = 0; });
  const glint = (px, py, g, a, col) => {
    x.strokeStyle = `rgba(${col},${a.toFixed(3)})`;
    x.lineWidth = .8;
    x.beginPath();
    x.moveTo(px - g, py); x.lineTo(px + g, py);
    x.moveTo(px, py - g * 1.4); x.lineTo(px, py + g * 1.4);
    x.stroke();
  };
  const paint = t => {
    x.clearRect(0, 0, w, h);
    if (!calm.matches) { ox += (tx - ox) * .08; oy += (ty - oy) * .08; }
    const lit = [];
    for (const s of stars) {
      const px = s.x - ox * s.d, py = s.y - oy * s.d;
      const near = Math.hypot(mx - px, my - py) < 90;
      const k = calm.matches ? 1 : .55 + .45 * Math.sin(t / 1000 * s.f + s.p);
      if (near && lit.length < 14) lit.push([px, py]);
      x.beginPath();
      x.arc(px, py, near ? s.r + .5 : s.r, 0, 6.2832);
      if (near) { x.fillStyle = '#9aa6ff'; x.shadowColor = '#9aa6ff'; x.shadowBlur = 6; }
      else x.fillStyle = s.pink ? `rgba(255,194,226,${(s.a * k).toFixed(3)})` : `rgba(183,182,242,${(s.a * k).toFixed(3)})`;
      x.fill();
      x.shadowBlur = 0;
      if (s.glint) glint(px, py, s.glint * (.7 + .3 * k), s.a * k * .8, s.pink ? '255,194,226' : '196,188,255');
    }
    if (calm.matches) return;
    for (let i = 0; i < lit.length; i++) {
      for (let j = i + 1; j < lit.length; j++) {
        const d = Math.hypot(lit[i][0] - lit[j][0], lit[i][1] - lit[j][1]);
        if (d > 85) continue;
        x.strokeStyle = `rgba(174,158,255,${((1 - d / 85) * .35).toFixed(3)})`;
        x.lineWidth = .7;
        x.beginPath(); x.moveTo(lit[i][0], lit[i][1]); x.lineTo(lit[j][0], lit[j][1]); x.stroke();
      }
    }
    if (!comet && t > next) comet = { x: w * (.45 + Math.random() * .55), y: Math.random() * h * .25, v: 11 + Math.random() * 5, len: 170 + Math.random() * 100, born: t };
    if (comet) {
      const a = Math.min(1, (t - comet.born) / 400);
      const ex = comet.x + comet.len, ey = comet.y - comet.len * .35;
      const g = x.createLinearGradient(comet.x, comet.y, ex, ey);
      g.addColorStop(0, `rgba(255,194,226,${a})`);
      g.addColorStop(.5, `rgba(174,158,255,${a * .4})`);
      g.addColorStop(1, 'rgba(174,158,255,0)');
      x.strokeStyle = g; x.lineWidth = 1.6; x.lineCap = 'round';
      x.beginPath(); x.moveTo(comet.x, comet.y); x.lineTo(ex, ey); x.stroke();
      x.fillStyle = `rgba(255,236,246,${a})`; x.shadowColor = '#ffc2e2'; x.shadowBlur = 10;
      x.beginPath(); x.arc(comet.x, comet.y, 1.8, 0, 6.2832); x.fill();
      x.shadowBlur = 0;
      comet.x -= comet.v; comet.y += comet.v * .35;
      if (comet.x + comet.len < 0 || comet.y > h + 50) { comet = null; next = t + 7000 + Math.random() * 9000; }
    }
  };
  const tick = t => {
    if (t - last > 33) { last = t; paint(t); }
    raf = requestAnimationFrame(tick);
  };
  const run = () => {
    cancelAnimationFrame(raf);
    paint(performance.now());
    if (!calm.matches && !document.hidden) raf = requestAnimationFrame(tick);
  };
  seed(); run();
  addEventListener('resize', () => { seed(); run(); });
  document.addEventListener('visibilitychange', run);
  calm.addEventListener('change', run);
}
// Forms with a save bar: show it once something changes; warn before leaving unsaved changes.
document.querySelectorAll('form[data-savebar]').forEach(f => {
  const bar = f.querySelector('.savebar');
  let dirty = false;
  f.addEventListener('change', e => {
    dirty = true;
    if (bar) bar.classList.remove('hidden');
    const box = e.target.closest('.cb');
    if (box) { box.classList.toggle('on', e.target.checked); box.classList.add('changed'); }
  });
  f.addEventListener('submit', () => { dirty = false; });
  f.querySelectorAll('[data-discard]').forEach(b => b.addEventListener('click', () => location.reload()));
  addEventListener('beforeunload', e => { if (dirty) e.preventDefault(); });
});
// "+ Add…" selects turn a pick into a ticked chip; without script the select's own value is sent.
document.querySelectorAll('select[data-add]').forEach(sel => sel.addEventListener('change', () => {
  const o = sel.selectedOptions[0];
  if (!o || !o.value) return;
  const chip = document.createElement('label');
  chip.className = 'chip';
  const box = document.createElement('input');
  box.type = 'checkbox'; box.name = sel.dataset.add + ':' + o.value; box.value = '1'; box.checked = true;
  chip.append(box, ' ' + o.textContent);
  sel.before(chip);
  o.remove();
  sel.value = '';
  if (sel.options.length < 2) sel.remove();
}));
"##;

#[cfg(test)]
mod tests {
    use super::CSS;

    #[test]
    fn phone_menu_shows_after_it_is_hidden() {
        let hidden = CSS.find(".mnav{display:none").expect("hidden by default");
        let shown = CSS.rfind(".mnav{display:block}").expect("shown on phones");
        assert!(shown > hidden, "the phone rule must come after the default or it never applies");
    }

    #[test]
    fn motion_stops_for_reduced_motion() {
        assert!(CSS.contains("@media (prefers-reduced-motion:reduce){*,*::before,*::after{transition:none!important;animation:none!important}}"));
        assert!(super::JS.contains("prefers-reduced-motion: reduce"), "the starfield must honour it too");
        assert!(super::JS.contains("document.hidden"), "the starfield must pause in a hidden tab");
    }
}
