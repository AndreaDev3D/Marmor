// The moving parts of the page: turntable, slider, gallery, materials. No network, no framework.
// Without this script every picture still shows and every gallery tile opens its large picture.
(function () {
  "use strict";
  var $ = function (q, el) { return (el || document).querySelector(q); };
  var all = function (q, el) { return Array.prototype.slice.call((el || document).querySelectorAll(q)); };
  var press = function (list, on) { list.forEach(function (b) { b.setAttribute("aria-pressed", String(b === on)); }); };

  /* Turntable: one film after the other; drag to turn the model by hand. */
  (function () {
    var hero = $(".hero"), stage = $(".stage"), films = all("video", stage), picks = all(".pick"), pause = $(".pause", hero);
    if (!films.length) return;
    var now = 0, still = window.matchMedia("(prefers-reduced-motion: reduce)").matches, seen = true, drag = null;
    var HOLD = 6, held = 0, last = 0; // seconds a still picture stays when its film cannot be played
    function bar(i, x) { picks[i].style.setProperty("--done", x); }
    function going() { return !still && seen && !drag && !document.hidden; }
    function run() {
      hero.classList.toggle("paused", still);
      pause.setAttribute("aria-label", still ? "Turn the model" : "Stop turning");
      if (going()) {
        var p = films[now].play();
        // Only a browser that refuses to play by itself stops the show: a missing film or a quick switch does not.
        if (p) p.catch(function (e) { if (e.name === "NotAllowedError") { still = true; hero.classList.add("paused"); } });
      }
      else films[now].pause();
    }
    function show(i) {
      films.forEach(function (f, k) {
        f.classList.toggle("on", k === i);
        if (k !== i) f.pause();
        bar(k, 0);
      });
      now = i;
      held = 0;
      films[i].preload = "auto";
      films[i].currentTime = 0;
      press(picks, picks[i]);
      run();
      // Fetch the next one in good time.
      if (!still) films[(i + 1) % films.length].preload = "auto";
    }
    films.forEach(function (f, i) {
      f.removeAttribute("loop");
      var file = $("source", f);
      if (file) file.addEventListener("error", function () { f.missing = true; });
      else f.missing = true;
      f.addEventListener("ended", function () { if (i === now && !drag) show((now + 1) % films.length); });
    });
    picks.forEach(function (b, i) { b.addEventListener("click", function () { show(i); }); });
    pause.addEventListener("click", function () { still = !still; run(); });
    stage.addEventListener("pointerdown", function (e) {
      if (e.button) return;
      drag = { x: e.clientX, t: films[now].currentTime };
      stage.setPointerCapture(e.pointerId);
      stage.classList.add("dragging");
      run();
    });
    stage.addEventListener("pointermove", function (e) {
      var f = films[now], d = f.duration;
      if (!drag || !d) return;
      var t = (drag.t + (e.clientX - drag.x) / stage.clientWidth * d * 0.9) % d;
      f.currentTime = t < 0 ? t + d : t;
    });
    ["pointerup", "pointercancel"].forEach(function (n) {
      stage.addEventListener(n, function () { drag = null; stage.classList.remove("dragging"); run(); });
    });
    requestAnimationFrame(function tick(t) {
      var f = films[now];
      if (f.missing) {
        if (going()) held += Math.min(0.1, (t - last) / 1000);
        bar(now, held / HOLD);
        if (held >= HOLD) show((now + 1) % films.length);
      } else if (f.duration) bar(now, f.currentTime / f.duration);
      last = t;
      requestAnimationFrame(tick);
    });
    new IntersectionObserver(function (e) { seen = e[0].isIntersecting; run(); }, { threshold: 0.15 }).observe(stage);
    document.addEventListener("visibilitychange", run);
    $(".picks").hidden = false;
    show(0);
  })();

  /* Slider over a walking animal. One film holds both pictures, the finished one above the wireframe, so the
     two can never drift apart; the canvas shows each on its side of the line. The still pictures lie below it. */
  (function () {
    var root = $(".live"), box = $(".compare", root), range = $("input", box), canvas = $("canvas", box), pause = $(".pause", root);
    var tabs = all("[data-live]"), pen = canvas.getContext("2d"), film = document.createElement("video");
    var still = window.matchMedia("(prefers-reduced-motion: reduce)").matches, seen = false, loaded = "", want = "antelope", ticking = false;
    film.muted = film.loop = film.playsInline = true;
    film.setAttribute("playsinline", "");
    function draw() {
      if (film.readyState < 2 || loaded !== want) return;
      var w = canvas.width, h = canvas.height, x = Math.round(w * range.value / 100);
      if (x > 0) pen.drawImage(film, 0, 0, x, h, 0, 0, x, h);
      if (x < w) pen.drawImage(film, x, h, w - x, h, x, 0, w - x, h);
      canvas.hidden = false;
    }
    function tick() {
      ticking = !film.paused;
      draw();
      if (ticking) requestAnimationFrame(tick);
    }
    function run() {
      root.classList.toggle("paused", still);
      pause.setAttribute("aria-label", still ? "Let the animal walk" : "Stop the animal");
      if (still || !seen || document.hidden) { film.pause(); return; }
      if (loaded !== want) { loaded = want; film.src = "assets/live/" + want + ".mp4"; }
      var p = film.play();
      if (p) p.catch(function (e) { if (e.name === "NotAllowedError") { still = true; root.classList.add("paused"); } });
    }
    film.addEventListener("playing", function () { if (!ticking) { ticking = true; tick(); } });
    range.addEventListener("input", function () { box.style.setProperty("--x", range.value + "%"); draw(); });
    pause.addEventListener("click", function () { still = !still; run(); });
    tabs.forEach(function (b) {
      b.addEventListener("click", function () {
        press(tabs, b);
        want = b.dataset.live;
        canvas.hidden = true;
        $(".done", box).src = "assets/live/" + want + ".webp";
        $(".wire", box).src = "assets/live/" + want + "-wire.webp";
        $(".done", box).alt = b.dataset.alt;
        ["near", "far", "bones"].forEach(function (k) { $("#live-" + k).textContent = b.dataset[k]; });
        run();
      });
    });
    range.hidden = pause.hidden = false;
    tabs[0].parentNode.hidden = false;
    new IntersectionObserver(function (e) { seen = e[0].isIntersecting; run(); }, { threshold: 0.2 }).observe(box);
    document.addEventListener("visibilitychange", run);
  })();

  /* Slider: finished picture against the same picture with its wireframe. */
  (function () {
    var box = $("#wireframes .compare"), range = $("input", box), tabs = all("[data-compare]");
    function set() { box.style.setProperty("--x", range.value + "%"); }
    range.addEventListener("input", set);
    range.hidden = false;
    set();
    tabs.forEach(function (b) {
      b.addEventListener("click", function () {
        press(tabs, b);
        var id = b.dataset.compare;
        $(".done", box).src = "assets/gallery/" + id + ".webp";
        $(".wire", box).src = "assets/gallery/" + id + "-wire.webp";
        $(".done", box).alt = b.textContent.trim() + ", finished";
        $("#compare-name").textContent = b.textContent.trim();
        $("#compare-note").textContent = b.dataset.note;
      });
    });
  })();

  /* Filters over a list: gallery and materials. */
  function filter(root, key, after) {
    var chips = all("[data-show]", root), items = all("[data-" + key + "]", root);
    chips.forEach(function (c) {
      c.addEventListener("click", function () {
        press(chips, c);
        var want = c.dataset.show;
        items.forEach(function (i) { i.hidden = want !== "all" && i.dataset[key] !== want; });
        if (after) after(want);
      });
    });
    $(".chips", root).hidden = false;
  }
  var shots = $("#gallery"), mats = $("#materials");
  filter(shots, "kind", function (w) { $(".shots", shots).classList.toggle("filtered", w !== "all"); });

  /* The first rows of the materials, then all of them on request. */
  var few = 40, more = $(".more", mats), tiles = all(".mats li", mats);
  function fold(want) {
    var folded = want === "all" && !more.dataset.open;
    if (want === "all") tiles.forEach(function (t, i) { t.hidden = folded && i >= few; });
    more.hidden = !folded;
  }
  filter(mats, "family", fold);
  $("button", more).addEventListener("click", function () { more.dataset.open = "1"; fold("all"); tiles[few].querySelector("button").focus(); });
  fold("all");

  /* Large view. */
  (function () {
    var box = $(".viewer"), pic = $(".viewer-pic img"), title = $("h3", box), foot = $(".viewer-foot"), list = [], at = 0, look = "";
    if (!box.showModal) return;
    function button(name, kind, src) {
      var b = document.createElement("button");
      b.type = "button";
      b.className = "chip";
      b.textContent = name;
      b.addEventListener("click", function () { look = kind; pic.src = src; pic.alt = title.textContent + ", " + name.toLowerCase(); press(all(".chip", foot), b); });
      return b;
    }
    function draw() {
      var el = list[at], a = $("a, button", el), big = a.getAttribute("href");
      title.textContent = a.dataset.name;
      foot.textContent = "";
      if (big) {
        var base = big.replace(/\.webp$/, ""), kinds = [button("Finished", "", big), button("Wireframe", "wire", base + "-wire.webp")];
        if (a.hasAttribute("data-ref")) kinds.push(button("Reference it was built from", "ref", base + "-ref.webp"));
        kinds.forEach(function (b) { foot.appendChild(b); });
        (look === "wire" ? kinds[1] : look === "ref" && kinds[2] || kinds[0]).click();
        // The neighbours, so the next step is instant.
        [1, -1].forEach(function (d) { new Image().src = $("a", list[(at + d + list.length) % list.length]).getAttribute("href"); });
      } else {
        pic.src = $("img", a).getAttribute("src");
        pic.alt = $("img", a).alt;
        var p = document.createElement("p"), c = document.createElement("code");
        p.textContent = a.title;
        c.textContent = 'smart_mat("' + a.dataset.id + '")';
        foot.appendChild(p);
        foot.appendChild(c);
      }
    }
    function step(d) { at = (at + d + list.length) % list.length; draw(); }
    function open(el) {
      list = all("li:not([hidden]):not(.yours)", el.parentNode);
      at = list.indexOf(el);
      look = "";
      draw();
      box.showModal();
      document.documentElement.style.overflow = "hidden";
    }
    all(".shot, .mats li").forEach(function (li) {
      li.addEventListener("click", function (e) {
        if (e.ctrlKey || e.metaKey || e.shiftKey) return;
        e.preventDefault();
        open(li);
      });
    });
    $(".prev", box).addEventListener("click", function () { step(-1); });
    $(".next", box).addEventListener("click", function () { step(1); });
    $(".close", box).addEventListener("click", function () { box.close(); });
    box.addEventListener("keydown", function (e) {
      if (e.key === "ArrowRight") step(1);
      if (e.key === "ArrowLeft") step(-1);
    });
    var from = null;
    $(".viewer-pic").addEventListener("pointerdown", function (e) { from = e.clientX; });
    $(".viewer-pic").addEventListener("pointerup", function (e) {
      var d = from === null ? 0 : e.clientX - from;
      from = null;
      if (Math.abs(d) > 50) step(d < 0 ? 1 : -1);
    });
    box.addEventListener("close", function () {
      document.documentElement.style.overflow = "";
      var a = $("a, button", list[at]);
      if (a) a.focus();
    });
  })();
})();
