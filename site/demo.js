"use strict";

// A terminal that paints like VDITerm does: only the cells that changed. Those light up for a moment.
(() => {
  const FADE = 700;
  const LINE = 24;
  const [TEXT, FAINT, YELLOW, BLUE, GREEN] = ["#cccccc", "#8a8a8a", "#e5e510", "#3b8eea", "#23d18b"];
  const PROMPT = [["~/shop", BLUE], ["$ ", TEXT]];
  const LOG = [
    [["da32466 ", YELLOW], ["首頁載入變快", TEXT]],
    [["c0bcab4 ", YELLOW], ["更新套件", TEXT]],
    [["10796c4 ", YELLOW], ["付款失敗時保留購物車", TEXT]],
    [["130b944 ", YELLOW], ["測試：空的購物車", TEXT]],
  ];
  const ANSWERS = {
    "git log": LOG,
    ls: [[["docs  src  tests  ", BLUE], ["package.json", TEXT]]],
    "npm test": [[["✓ ", GREEN], ["購物車", TEXT]], [["✓ ", GREEN], ["付款", TEXT]], [["✓ ", GREEN], ["首頁", TEXT]]],
  };
  const WIDE = /[\u1100-\u115f\u2e80-\ua4cf\uac00-\ud7a3\uf900-\ufaff\ufe30-\ufe6f\uff00-\uff60\uffe0-\uffe6]|\p{Extended_Pictographic}/u;

  const screen = document.querySelector(".screen");
  const canvas = screen.querySelector("canvas");
  const input = screen.querySelector("input");
  const count = document.querySelector(".count");
  const pen = canvas.getContext("2d");
  const still = matchMedia("(prefers-reduced-motion: reduce)");

  let done = [[...PROMPT, ["git log", TEXT]], ...LOG];
  let cells = [];
  let lit = [];
  let cols = 0;
  let rows = 0;
  let width = 0;
  let running = false;

  const everything = () => document.querySelector("[name=how]:checked").value === "all";

  function arrange() {
    const lines = [];
    for (const line of [...done, [...PROMPT, [input.value, TEXT]]]) {
      let row = [];
      for (const [text, color] of line) {
        for (const letter of text) {
          const size = WIDE.test(letter) ? 2 : 1;
          if (row.length + size > cols) {
            lines.push(row);
            row = [];
          }
          row.push(letter + color);
          if (size === 2) row.push("");
        }
      }
      if (row.length === cols) {
        lines.push(row);
        row = [];
      }
      lines.push(row);
    }
    lines.at(-1).push("█" + TEXT);
    const seen = lines.slice(-rows);
    return Array.from({ length: cols * rows }, (_, i) => seen[Math.floor(i / cols)]?.[i % cols] ?? " ");
  }

  function paint(i, heat) {
    const [x, y] = [(i % cols) * width, Math.floor(i / cols) * LINE];
    const size = cells[i + 1] === "" && (i + 1) % cols ? 2 : 1;
    pen.fillStyle = "#1e1e1e";
    pen.fillRect(x, y, width * size, LINE);
    if (heat > 0) {
      pen.fillStyle = `rgb(255 176 0 / ${heat * 0.9})`;
      pen.fillRect(x, y, width * size, LINE);
    }
    const letter = cells[i].slice(0, -7);
    pen.fillStyle = cells[i].slice(-7);
    if (letter === "█") {
      pen.fillRect(x, y + 2, width, LINE - 4);
    } else if (letter) {
      if (heat > 0.4) pen.fillStyle = "#211a10";
      pen.fillText(letter, x + (width * size) / 2, y + LINE / 2 + 1);
    }
  }

  function fade(now) {
    running = false;
    lit.forEach((since, i) => {
      if (cells[i] === "") return;
      const heat = still.matches ? 1 : Math.max(0, 1 - (now - since) / FADE);
      paint(i, heat);
      if (heat === 0) delete lit[i];
      else if (!still.matches) running = true;
    });
    if (running) requestAnimationFrame(fade);
  }

  function show(quiet) {
    const before = cells;
    cells = arrange();
    const all = everything();
    const now = performance.now();
    if (still.matches) {
      lit = [];
      cells.forEach((cell, i) => cell !== "" && paint(i, 0));
    }
    let painted = 0;
    cells.forEach((cell, i) => {
      if (!all && cell === before[i]) return;
      painted++;
      lit[cell === "" ? i - 1 : i] = quiet ? now - FADE : now;
    });
    if (!painted) return;
    if (!quiet) count.textContent = `剛才畫了 ${painted} 格，整個畫面有 ${cells.length} 格。`;
    if (!running) {
      running = true;
      requestAnimationFrame(fade);
    }
  }

  function fit() {
    const [w, h] = [canvas.clientWidth, canvas.clientHeight];
    const scale = devicePixelRatio;
    canvas.width = w * scale;
    canvas.height = h * scale;
    pen.setTransform(scale, 0, 0, scale, 0, 0);
    pen.font = `16px "Cascadia Mono", Consolas, "SF Mono", Menlo, "PingFang TC", "Microsoft JhengHei UI", monospace`;
    pen.textAlign = "center";
    pen.textBaseline = "middle";
    width = Math.round(pen.measureText("M").width * scale) / scale;
    cols = Math.floor(w / width);
    rows = Math.floor(h / LINE);
    cells = [];
    lit = [];
    show(true);
  }

  function enter() {
    const typed = input.value.trim();
    done.push([...PROMPT, [input.value, TEXT]]);
    if (typed === "clear") done = [];
    else if (typed) done.push(...(ANSWERS[typed] ?? [[[`${typed}：這裡只是示範，可以試試 git log、ls、npm test 或 clear`, FAINT]]]));
    done = done.slice(-60);
    input.value = "";
    show();
  }

  let touched = false;
  input.addEventListener("input", () => {
    touched = true;
    show();
  });
  input.addEventListener("focus", () => (touched = true));
  input.addEventListener("keydown", (event) => {
    if (event.key === "Enter" && !event.isComposing) enter();
  });
  document.querySelectorAll("[name=how]").forEach((radio) => radio.addEventListener("change", () => show()));
  new ResizeObserver(fit).observe(canvas);

  const text = "npm test";
  function type() {
    if (touched || input.value.length === text.length) return;
    input.value = text.slice(0, input.value.length + 1);
    show();
    setTimeout(type, 170);
  }
  if (!still.matches) setTimeout(type, 900);
})();
