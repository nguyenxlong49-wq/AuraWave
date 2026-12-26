/**
 * AuraWave Android v2.3 — Minimal Form × Subtle Glassmorphism Edition (Official Figma Plugin API)
 * Cách chạy trực tiếp trên Figma:
 * 1. Mở file Figma: https://www.figma.com/design/bQ449Gs3dHflIZRZ9qkeQP
 * 2. Nhấn Ctrl + / (hoặc Menu Figma -> Plugins -> Development -> Open Console)
 * 3. Copy toàn bộ nội dung file này dán vào Console và nhấn Enter!
 */
(async () => {
  await Promise.all([
    figma.loadFontAsync({ family: "Inter", style: "Light" }).catch(() => null),
    figma.loadFontAsync({ family: "Inter", style: "Regular" }),
    figma.loadFontAsync({ family: "Inter", style: "Medium" }),
    figma.loadFontAsync({ family: "Inter", style: "Semi Bold" }),
    figma.loadFontAsync({ family: "Inter", style: "Bold" }),
  ]);

  const rgb = (r, g, b) => ({ r: r / 255, g: g / 255, b: b / 255 });
  const solid = (r, g, b, opacity = 1) => ({ type: "SOLID", color: rgb(r, g, b), opacity });
  const softGrad = (c1, c2, a1 = 1, a2 = 1) => ({
    type: "GRADIENT_LINEAR",
    gradientTransform: [[0.55, 0.85, 0], [-0.85, 0.55, 0.4]],
    gradientStops: [
      { position: 0, color: { ...rgb(c1[0], c1[1], c1[2]), a: a1 } },
      { position: 1, color: { ...rgb(c2[0], c2[1], c2[2]), a: a2 } },
    ],
  });

  // Minimal + Whisper Glass Palette
  const BG_DEEP = [10, 11, 14];       // #0A0B0E matte obsidian
  const TXT_PRI = [245, 247, 250];    // #F5F7FA soft pearl white
  const TXT_SEC = [154, 161, 173];    // #9AA1AD calm slate
  const TXT_MUT = [98, 105, 118];     // #626976 subtle muted
  const ACC_ICE = [110, 231, 183];    // #6EE7B7 soft mint-ice accent

  function applyGlass(node, fillAlpha = 0.055, strokeAlpha = 0.09, blurRadius = 26) {
    node.fills = [solid(255, 255, 255, fillAlpha)];
    node.strokes = [solid(255, 255, 255, strokeAlpha)];
    node.strokeWeight = 1;
    node.effects = [
      { type: "BACKGROUND_BLUR", radius: blurRadius, visible: true },
    ];
  }

  function applyDarkGlass(node, fillAlpha = 0.62, strokeAlpha = 0.1, blurRadius = 30) {
    node.fills = [solid(16, 18, 23, fillAlpha)];
    node.strokes = [solid(255, 255, 255, strokeAlpha)];
    node.strokeWeight = 1;
    node.effects = [
      { type: "BACKGROUND_BLUR", radius: blurRadius, visible: true },
      {
        type: "DROP_SHADOW",
        color: { r: 0, g: 0, b: 0, a: 0.36 },
        offset: { x: 0, y: 12 },
        radius: 32,
        spread: 0,
        visible: true,
        blendMode: "NORMAL",
      },
    ];
  }

  function mkAuto(dir, opts = {}) {
    const f = figma.createFrame();
    f.layoutMode = dir;
    f.primaryAxisSizingMode = "AUTO";
    f.counterAxisSizingMode = "AUTO";
    f.fills = [];
    if (opts.name) f.name = opts.name;
    if (opts.gap !== undefined) f.itemSpacing = opts.gap;
    if (opts.px !== undefined) {
      f.paddingLeft = opts.px;
      f.paddingRight = opts.px;
    }
    if (opts.py !== undefined) {
      f.paddingTop = opts.py;
      f.paddingBottom = opts.py;
    }
    if (opts.pl !== undefined) f.paddingLeft = opts.pl;
    if (opts.pr !== undefined) f.paddingRight = opts.pr;
    if (opts.pt !== undefined) f.paddingTop = opts.pt;
    if (opts.pb !== undefined) f.paddingBottom = opts.pb;
    if (opts.radius !== undefined) f.cornerRadius = opts.radius;
    return f;
  }

  function mkText(chars, size, style = "Regular", color = TXT_PRI, opacity = 1, width = null, trackingPct = 0) {
    const t = figma.createText();
    t.fontName = { family: "Inter", style };
    t.fontSize = size;
    if (trackingPct !== 0) {
      t.letterSpacing = { unit: "PERCENT", value: trackingPct };
    }
    t.characters = chars;
    t.fills = [solid(color[0], color[1], color[2], opacity)];
    if (width !== null) {
      t.resize(width, t.height);
      t.textAutoResize = "HEIGHT";
    }
    return t;
  }

  // Thin 1.6px minimalist stroke icons
  const SVGS = {
    home: (c) => `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M3 10.5L12 3l9 7.5V20a1 1 0 0 1-1 1h-5.5v-6h-5v6H4a1 1 0 0 1-1-1v-9.5Z" stroke="${c}" stroke-width="1.6" stroke-linejoin="round"/></svg>`,
    search: (c) => `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><circle cx="11" cy="11" r="6.8" stroke="${c}" stroke-width="1.6"/><path d="m20 20-3.8-3.8" stroke="${c}" stroke-width="1.6" stroke-linecap="round"/></svg>`,
    library: (c) => `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M5 5v14M10 5v14M15 6l4.5 13" stroke="${c}" stroke-width="1.6" stroke-linecap="round"/></svg>`,
    chart: (c) => `<svg width="20" height="20" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M5 19v-7M12 19V5M19 19v-9" stroke="${c}" stroke-width="1.6" stroke-linecap="round"/></svg>`,
    play: (c) => `<svg width="16" height="16" viewBox="0 0 24 24" fill="${c}" xmlns="http://www.w3.org/2000/svg"><path d="M7.5 5.5v13l10.5-6.5-10.5-6.5Z"/></svg>`,
    pause: (c) => `<svg width="16" height="16" viewBox="0 0 24 24" fill="${c}" xmlns="http://www.w3.org/2000/svg"><rect x="6.5" y="5" width="3.5" height="14" rx="1.2"/><rect x="14" y="5" width="3.5" height="14" rx="1.2"/></svg>`,
    download: (c) => `<svg width="15" height="15" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M12 4.5v10.5m0 0-3.8-3.8m3.8 3.8 3.8-3.8M5.5 19h13" stroke="${c}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
    check: (c) => `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="m5.5 12.5 4.2 4.2L18.5 7.5" stroke="${c}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
    sparkle: (c) => `<svg width="14" height="14" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M12 3l1.9 5.8L19.5 11l-5.6 2.2L12 19l-1.9-5.8L4.5 11l5.6-2.2L12 3Z" stroke="${c}" stroke-width="1.5" stroke-linejoin="round"/></svg>`,
    shield: (c) => `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M12 3.2l6.8 2.8v5.8c0 4.3-2.9 7.5-6.8 8.8-3.9-1.3-6.8-4.5-6.8-8.8V6l6.8-2.8Z" stroke="${c}" stroke-width="1.5" stroke-linejoin="round"/></svg>`,
    minimize: (c) => `<svg width="13" height="13" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="m6 9 6 6 6-6" stroke="${c}" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
    skipBack: (c) => `<svg width="22" height="22" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M6 6v12M18 6l-8.5 6L18 18V6Z" stroke="${c}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
    skipFwd: (c) => `<svg width="22" height="22" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M18 6v12M6 6l8.5 6L6 18V6Z" stroke="${c}" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
    shuffle: (c) => `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M16 4h4v4M4 20L20 4M20 16v4h-4M15 15l5 5M4 4l5 5" stroke="${c}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
    repeat: (c) => `<svg width="18" height="18" viewBox="0 0 24 24" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="m17 3 3 3-3 3M4 11v-1a4 4 0 0 1 4-4h12M7 21l-3-3 3-3M20 13v1a4 4 0 0 1-4 4H4" stroke="${c}" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"/></svg>`,
    statusIcons: `<svg width="62" height="12" viewBox="0 0 62 12" fill="none" xmlns="http://www.w3.org/2000/svg"><path d="M2 10h1.6V7.5H2V10Zm3.8 0h1.6V5.8H5.8V10Zm3.8 0h1.6V4H9.6V10Zm3.8 0H15V2h-1.6v8Z" fill="#F5F7FA" fill-opacity="0.82"/><path d="M22 4c2.8-2.1 6.8-2.1 9.6 0L26.8 10 22 4Z" fill="#F5F7FA" fill-opacity="0.82"/><rect x="39" y="2.2" width="18" height="7.6" rx="2" stroke="#F5F7FA" stroke-opacity="0.65" stroke-width="1.1"/><rect x="40.8" y="3.9" width="12.5" height="4.2" rx="1" fill="#F5F7FA" fill-opacity="0.88"/></svg>`,
  };

  function mkIcon(svgStr, w, h = w, name = "icon") {
    const n = figma.createNodeFromSvg(svgStr);
    n.name = name;
    n.resize(w, h);
    return n;
  }

  // Minimalist Muted Editorial Artwork Tile (subtle, desaturated tones + fine inner 1px glass border)
  function mkMinimalArt(size, c1, c2, tag = "", radius = 12) {
    const pad = Math.max(6, Math.round(size * 0.1));
    const box = mkAuto("VERTICAL", { name: "MinimalArt", px: pad, py: pad, radius });
    box.primaryAxisSizingMode = "FIXED";
    box.counterAxisSizingMode = "FIXED";
    box.resize(size, size);
    box.primaryAxisAlignItems = "MAX";
    box.counterAxisAlignItems = "MIN";
    box.fills = [softGrad(c1, c2)];
    box.strokes = [solid(255, 255, 255, 0.11)];
    box.strokeWeight = 1;
    if (size >= 96 && tag) {
      box.appendChild(mkText(tag, size >= 220 ? 13 : 10, "Medium", TXT_PRI, 0.72, null, 4));
    }
    return box;
  }

  function mkStatusBar() {
    const bar = mkAuto("HORIZONTAL", { name: "Android/StatusBar", pl: 24, pr: 22, pt: 12, pb: 6 });
    bar.primaryAxisSizingMode = "FIXED";
    bar.counterAxisSizingMode = "FIXED";
    bar.resize(412, 36);
    bar.primaryAxisAlignItems = "SPACE_BETWEEN";
    bar.counterAxisAlignItems = "CENTER";
    bar.appendChild(mkText("10:40", 12, "Medium", TXT_PRI, 0.86));
    bar.appendChild(mkIcon(SVGS.statusIcons, 62, 12, "icon/status"));
    return bar;
  }

  function mkGestureBar() {
    const bar = mkAuto("HORIZONTAL", { name: "Android/GestureBar", py: 7 });
    bar.primaryAxisSizingMode = "FIXED";
    bar.counterAxisSizingMode = "FIXED";
    bar.resize(412, 18);
    bar.primaryAxisAlignItems = "CENTER";
    bar.counterAxisAlignItems = "CENTER";
    const pill = figma.createRectangle();
    pill.resize(104, 3.5);
    pill.cornerRadius = 99;
    pill.fills = [solid(255, 255, 255, 0.24)];
    bar.appendChild(pill);
    return bar;
  }

  // Clean old Android components before creating Minimal-Glass v2.3 components
  for (const n of [...figma.currentPage.children]) {
    if (n.name.startsWith("Android/") || n.name.startsWith("Android v2/") || n.name.startsWith("MinimalGlass/")) {
      n.remove();
    }
  }

  // Reusable Component 1: MinimalGlass/TrackRow (Airy borderless row, subtle glass download button)
  const compTrackRow = figma.createComponent();
  compTrackRow.name = "MinimalGlass/TrackRow";
  compTrackRow.layoutMode = "HORIZONTAL";
  compTrackRow.counterAxisAlignItems = "CENTER";
  compTrackRow.itemSpacing = 14;
  compTrackRow.paddingLeft = 4;
  compTrackRow.paddingRight = 4;
  compTrackRow.paddingTop = 6;
  compTrackRow.paddingBottom = 6;
  compTrackRow.resize(364, 56);
  compTrackRow.primaryAxisSizingMode = "FIXED";
  compTrackRow.counterAxisSizingMode = "AUTO";
  compTrackRow.fills = [];
  compTrackRow.x = 1640;
  compTrackRow.y = 1050;
  compTrackRow.appendChild(mkMinimalArt(44, [42, 52, 65], [22, 26, 34], "", 10));
  const trMeta = mkAuto("VERTICAL", { name: "Meta", gap: 3 });
  const trTitle = mkText("Đưa Nhau Đi Trốn", 14, "Medium", TXT_PRI);
  const trSub = mkText("Đen Vâu ft. Linh Cáo · 3:13", 12, "Regular", TXT_SEC, 0.85);
  trMeta.appendChild(trTitle);
  trMeta.appendChild(trSub);
  compTrackRow.appendChild(trMeta);
  trMeta.layoutSizingHorizontal = "FILL";
  const propRowTitle = compTrackRow.addComponentProperty("Title", "TEXT", "Đưa Nhau Đi Trốn");
  const propRowSub = compTrackRow.addComponentProperty("Subtitle", "TEXT", "Đen Vâu ft. Linh Cáo · 3:13");
  trTitle.componentPropertyReferences = { characters: propRowTitle };
  trSub.componentPropertyReferences = { characters: propRowSub };
  const trDlBtn = mkAuto("HORIZONTAL", { name: "GlassOfflineBtn", px: 8, py: 8, radius: 99 });
  applyGlass(trDlBtn, 0.045, 0.08, 18);
  trDlBtn.appendChild(mkIcon(SVGS.download("#9AA1AD"), 14, 14, "icon/download"));
  compTrackRow.appendChild(trDlBtn);

  // Reusable Component 2: MinimalGlass/TasteCard (Subtle frosted glass card, calm typography)
  const compTasteCard = figma.createComponent();
  compTasteCard.name = "MinimalGlass/TasteCard";
  compTasteCard.layoutMode = "VERTICAL";
  compTasteCard.itemSpacing = 8;
  compTasteCard.paddingLeft = 10;
  compTasteCard.paddingRight = 10;
  compTasteCard.paddingTop = 10;
  compTasteCard.paddingBottom = 12;
  compTasteCard.cornerRadius = 16;
  compTasteCard.resize(162, 220);
  compTasteCard.primaryAxisSizingMode = "AUTO";
  compTasteCard.counterAxisSizingMode = "FIXED";
  applyGlass(compTasteCard, 0.04, 0.08, 24);
  compTasteCard.x = 2030;
  compTasteCard.y = 1050;
  compTasteCard.appendChild(mkMinimalArt(142, [49, 64, 62], [24, 29, 36], "FOR YOU", 12));
  const tcTitle = mkText("Thức Giấc", 13, "Medium", TXT_PRI, 1, 142);
  const tcArtist = mkText("Da LAB", 11, "Regular", TXT_SEC, 0.85, 142);
  const tcReason = mkText("· Hợp gu Đen Vâu", 10, "Medium", ACC_ICE, 0.9, 142);
  compTasteCard.appendChild(tcTitle);
  compTasteCard.appendChild(tcArtist);
  compTasteCard.appendChild(tcReason);
  const propCardTitle = compTasteCard.addComponentProperty("Title", "TEXT", "Thức Giấc");
  const propCardArtist = compTasteCard.addComponentProperty("Artist", "TEXT", "Da LAB");
  const propCardReason = compTasteCard.addComponentProperty("Reason", "TEXT", "· Hợp gu Đen Vâu");
  tcTitle.componentPropertyReferences = { characters: propCardTitle };
  tcArtist.componentPropertyReferences = { characters: propCardArtist };
  tcReason.componentPropertyReferences = { characters: propCardReason };

  // Reusable Component 3: MinimalGlass/FloatingMiniPlayer (Frosted Floating Glass Capsule)
  const compMini = figma.createComponent();
  compMini.name = "MinimalGlass/FloatingMiniPlayer";
  compMini.layoutMode = "VERTICAL";
  compMini.itemSpacing = 7;
  compMini.paddingLeft = 10;
  compMini.paddingRight = 12;
  compMini.paddingTop = 9;
  compMini.paddingBottom = 0;
  compMini.cornerRadius = 18;
  compMini.resize(372, 60);
  compMini.primaryAxisSizingMode = "AUTO";
  compMini.counterAxisSizingMode = "FIXED";
  applyDarkGlass(compMini, 0.66, 0.11, 30);
  compMini.x = 2210;
  compMini.y = 1050;
  const mpRow = mkAuto("HORIZONTAL", { name: "Row", gap: 11 });
  mpRow.counterAxisAlignItems = "CENTER";
  mpRow.appendChild(mkMinimalArt(38, [78, 60, 46], [30, 27, 32], "", 10));
  const mpTexts = mkAuto("VERTICAL", { name: "Texts", gap: 2 });
  mpTexts.appendChild(mkText("Đưa Nhau Đi Trốn", 13, "Medium", TXT_PRI));
  mpTexts.appendChild(mkText("Đen Vâu · Offline 0ms", 11, "Regular", TXT_SEC, 0.8));
  mpRow.appendChild(mpTexts);
  const mpPlayBtn = mkAuto("HORIZONTAL", { name: "GlassPlayBtn", px: 9, py: 9, radius: 99 });
  applyGlass(mpPlayBtn, 0.11, 0.14, 16);
  mpPlayBtn.appendChild(mkIcon(SVGS.pause("#F5F7FA"), 14, 14, "icon/pause"));
  mpRow.appendChild(mpPlayBtn);
  compMini.appendChild(mpRow);
  mpRow.layoutSizingHorizontal = "FILL";
  mpTexts.layoutSizingHorizontal = "FILL";
  const mpProgBg = mkAuto("HORIZONTAL", { name: "HairlineProgress" });
  mpProgBg.resize(348, 1.5);
  mpProgBg.fills = [solid(255, 255, 255, 0.08)];
  const mpProgFill = figma.createRectangle();
  mpProgFill.resize(142, 1.5);
  mpProgFill.fills = [solid(245, 247, 250, 0.82)];
  mpProgBg.appendChild(mpProgFill);
  compMini.appendChild(mpProgBg);
  mpProgBg.layoutSizingHorizontal = "FILL";

  // Reusable Component 4: MinimalGlass/FloatingTabDock (Clean minimal pill bar with subtle glass)
  const compNav = figma.createComponent();
  compNav.name = "MinimalGlass/FloatingTabDock";
  compNav.layoutMode = "HORIZONTAL";
  compNav.primaryAxisAlignItems = "SPACE_BETWEEN";
  compNav.counterAxisAlignItems = "CENTER";
  compNav.paddingLeft = 28;
  compNav.paddingRight = 28;
  compNav.paddingTop = 10;
  compNav.paddingBottom = 10;
  compNav.cornerRadius = 999;
  compNav.resize(372, 54);
  compNav.primaryAxisSizingMode = "FIXED";
  compNav.counterAxisSizingMode = "AUTO";
  applyDarkGlass(compNav, 0.58, 0.09, 28);
  compNav.x = 2610;
  compNav.y = 1050;
  for (const [label, iconFn, active] of [
    ["Khám phá", SVGS.home, true],
    ["Tìm kiếm", SVGS.search, false],
    ["Thịnh hành", SVGS.chart, false],
    ["Thư viện", SVGS.library, false],
  ]) {
    const tab = mkAuto("VERTICAL", { name: `Tab/${label}`, gap: 4 });
    tab.counterAxisAlignItems = "CENTER";
    tab.appendChild(mkIcon(iconFn(active ? "#F5F7FA" : "#626976"), 19, 19, `icon/${label}`));
    const dot = figma.createEllipse();
    dot.resize(4, 4);
    dot.fills = [solid(110, 231, 183, active ? 0.95 : 0)];
    tab.appendChild(dot);
    compNav.appendChild(tab);
  }

  function mkGlassChip(text, active = false) {
    const chip = mkAuto("HORIZONTAL", { name: `Chip/${text}`, px: 14, py: 7, radius: 999 });
    if (active) {
      applyGlass(chip, 0.14, 0.22, 22);
      chip.appendChild(mkText(text, 12, "Medium", TXT_PRI));
    } else {
      applyGlass(chip, 0.035, 0.07, 18);
      chip.appendChild(mkText(text, 12, "Regular", TXT_SEC));
    }
    return chip;
  }

  function mkFloatingGlassDock() {
    const dock = mkAuto("VERTICAL", { name: "FloatingGlassDock", gap: 8 });
    dock.counterAxisAlignItems = "CENTER";
    dock.appendChild(compMini.createInstance());
    dock.appendChild(compNav.createInstance());
    dock.appendChild(mkGestureBar());
    return dock;
  }

  function prepScreen(name, xPos, ambientTopRgb = [22, 32, 34]) {
    let f = figma.currentPage.children.find((n) => n.type === "FRAME" && n.name === name);
    if (!f) {
      f = figma.createFrame();
      figma.currentPage.appendChild(f);
    }
    for (const ch of [...f.children]) ch.remove();
    f.name = name;
    f.layoutMode = "VERTICAL";
    f.primaryAxisSizingMode = "FIXED";
    f.counterAxisSizingMode = "FIXED";
    f.primaryAxisAlignItems = "SPACE_BETWEEN";
    f.resize(412, 915);
    f.x = xPos;
    f.y = 80;
    f.cornerRadius = 38;
    f.clipsContent = true;
    // Whisper-subtle ambient top glow fading into pure matte #0A0B0E
    f.fills = [
      {
        type: "GRADIENT_LINEAR",
        gradientTransform: [[0, 1, 0], [-1, 0, 1]],
        gradientStops: [
          { position: 0, color: { ...rgb(ambientTopRgb[0], ambientTopRgb[1], ambientTopRgb[2]), a: 1 } },
          { position: 0.42, color: { ...rgb(BG_DEEP[0], BG_DEEP[1], BG_DEEP[2]), a: 1 } },
          { position: 1, color: { ...rgb(BG_DEEP[0], BG_DEEP[1], BG_DEEP[2]), a: 1 } },
        ],
      },
    ];
    f.strokes = [solid(255, 255, 255, 0.11)];
    f.strokeWeight = 1;
    return f;
  }

  // ==================== SCREEN 1: MINIMAL HOME ====================
  const sHome = prepScreen("Android — Trang chủ", 1640, [20, 34, 34]);
  const hTop = mkAuto("VERTICAL", { name: "HomeContent", gap: 18 });
  hTop.appendChild(mkStatusBar());
  const hBody = mkAuto("VERTICAL", { name: "ScrollBody", gap: 20, px: 24 });

  // Minimal Header
  const brandRow = mkAuto("HORIZONTAL", { name: "BrandHeader" });
  brandRow.primaryAxisAlignItems = "SPACE_BETWEEN";
  brandRow.counterAxisAlignItems = "CENTER";
  const greetCol = mkAuto("VERTICAL", { name: "GreetCol", gap: 2 });
  greetCol.appendChild(mkText("AURAWAVE", 10, "Semi Bold", TXT_MUT, 0.9, null, 14));
  greetCol.appendChild(mkText("Buổi sáng êm dịu", 22, "Medium", TXT_PRI, 1, null, -2));
  brandRow.appendChild(greetCol);
  const searchOrb = mkAuto("HORIZONTAL", { name: "GlassSearchOrb", px: 10, py: 10, radius: 999 });
  applyGlass(searchOrb, 0.055, 0.1, 20);
  searchOrb.appendChild(mkIcon(SVGS.search("#F5F7FA"), 16, 16, "icon/search"));
  brandRow.appendChild(searchOrb);
  hBody.appendChild(brandRow);
  brandRow.layoutSizingHorizontal = "FILL";

  // Subtle Frosted Filter Chips
  const chipRow = mkAuto("HORIZONTAL", { name: "FilterBar", gap: 8 });
  chipRow.appendChild(mkGlassChip("Tất cả", true));
  chipRow.appendChild(mkGlassChip("Thịnh hành"));
  chipRow.appendChild(mkGlassChip("V-Pop"));
  chipRow.appendChild(mkGlassChip("Indie"));
  hBody.appendChild(chipRow);

  // Subtle Glass "Hợp Gu Của Bạn" Section
  const tasteGlass = mkAuto("VERTICAL", { name: "GlassTastePanel", gap: 12, px: 14, py: 14, radius: 20 });
  applyGlass(tasteGlass, 0.045, 0.09, 28);
  const tasteHdr = mkAuto("HORIZONTAL", { name: "TasteHeader" });
  tasteHdr.primaryAxisAlignItems = "SPACE_BETWEEN";
  tasteHdr.counterAxisAlignItems = "CENTER";
  const tasteLeft = mkAuto("HORIZONTAL", { name: "TasteTitle", gap: 7 });
  tasteLeft.counterAxisAlignItems = "CENTER";
  tasteLeft.appendChild(mkIcon(SVGS.sparkle("#6EE7B7"), 14, 14, "icon/sparkle"));
  tasteLeft.appendChild(mkText("Hợp gu của bạn", 14, "Medium", TXT_PRI));
  tasteHdr.appendChild(tasteLeft);
  tasteHdr.appendChild(mkText("Đen Vâu · Hoàng Dũng", 11, "Regular", TXT_SEC, 0.8));
  tasteGlass.appendChild(tasteHdr);
  tasteHdr.layoutSizingHorizontal = "FILL";

  const cardRow = mkAuto("HORIZONTAL", { name: "TasteCards", gap: 12 });
  const cInst1 = compTasteCard.createInstance();
  cInst1.setProperties({ [propCardTitle]: "Thức Giấc", [propCardArtist]: "Da LAB", [propCardReason]: "· Hợp gu Đen Vâu" });
  const cInst2 = compTasteCard.createInstance();
  cInst2.setProperties({ [propCardTitle]: "Đôi Mươi", [propCardArtist]: "Hoàng Dũng", [propCardReason]: "· Hợp gu Acoustic" });
  cardRow.appendChild(cInst1);
  cardRow.appendChild(cInst2);
  tasteGlass.appendChild(cardRow);
  hBody.appendChild(tasteGlass);
  tasteGlass.layoutSizingHorizontal = "FILL";

  // Airy Editorial Trending List
  const trHdr = mkAuto("HORIZONTAL", { name: "TrendingHeader" });
  trHdr.primaryAxisAlignItems = "SPACE_BETWEEN";
  trHdr.counterAxisAlignItems = "CENTER";
  trHdr.appendChild(mkText("Thịnh hành tại Việt Nam", 14, "Medium", TXT_PRI));
  trHdr.appendChild(mkText("Top 20", 11, "Regular", TXT_MUT));
  hBody.appendChild(trHdr);
  trHdr.layoutSizingHorizontal = "FILL";

  const listCol = mkAuto("VERTICAL", { name: "MinimalList", gap: 6 });
  const r1 = compTrackRow.createInstance();
  r1.setProperties({ [propRowTitle]: "01   SUPERCAR", [propRowSub]: "Sơn Tùng M-TP · 3:42" });
  const r2 = compTrackRow.createInstance();
  r2.setProperties({ [propRowTitle]: "02   Tìm Em (Live)", [propRowSub]: "Quốc Thiên · 4:18" });
  listCol.appendChild(r1);
  listCol.appendChild(r2);
  r1.layoutSizingHorizontal = "FILL";
  r2.layoutSizingHorizontal = "FILL";
  hBody.appendChild(listCol);
  listCol.layoutSizingHorizontal = "FILL";

  hTop.appendChild(hBody);
  hBody.layoutSizingHorizontal = "FILL";
  sHome.appendChild(hTop);
  hTop.layoutSizingHorizontal = "FILL";
  const homeDock = mkFloatingGlassDock();
  sHome.appendChild(homeDock);
  homeDock.layoutSizingHorizontal = "FILL";

  // ==================== SCREEN 2: MINIMAL NOW PLAYING ====================
  const sNow = prepScreen("Android — Đang phát", 2092, [42, 33, 28]);
  const npTop = mkAuto("VERTICAL", { name: "NowPlayingContent", gap: 20 });
  npTop.appendChild(mkStatusBar());
  const npBody = mkAuto("VERTICAL", { name: "Body", gap: 24, px: 28 });
  npBody.counterAxisAlignItems = "CENTER";

  const npHdr = mkAuto("HORIZONTAL", { name: "MinimalTopBar" });
  npHdr.primaryAxisAlignItems = "SPACE_BETWEEN";
  npHdr.counterAxisAlignItems = "CENTER";
  const downOrb = mkAuto("HORIZONTAL", { name: "CollapseGlass", px: 9, py: 9, radius: 999 });
  applyGlass(downOrb, 0.05, 0.09, 20);
  downOrb.appendChild(mkIcon(SVGS.minimize("#F5F7FA"), 14, 14, "icon/down"));
  npHdr.appendChild(downOrb);
  npHdr.appendChild(mkText("ĐÀI PHÁT HỢP GU", 10, "Medium", TXT_SEC, 0.78, null, 10));
  const dlOrb = mkAuto("HORIZONTAL", { name: "OfflineGlass", px: 9, py: 9, radius: 999 });
  applyGlass(dlOrb, 0.07, 0.14, 20);
  dlOrb.appendChild(mkIcon(SVGS.check("#6EE7B7"), 14, 14, "icon/cached"));
  npHdr.appendChild(dlOrb);
  npBody.appendChild(npHdr);
  npHdr.layoutSizingHorizontal = "FILL";

  // Clean floating artwork with generous negative space
  const heroArt = mkMinimalArt(316, [84, 62, 46], [26, 23, 28], "ĐEN VÂU", 24);
  heroArt.effects = [
    {
      type: "DROP_SHADOW",
      color: { r: 0, g: 0, b: 0, a: 0.45 },
      offset: { x: 0, y: 24 },
      radius: 48,
      spread: 0,
      visible: true,
      blendMode: "NORMAL",
    },
  ];
  npBody.appendChild(heroArt);

  // Calm Minimal Typography
  const npTitleBlock = mkAuto("VERTICAL", { name: "SongMeta", gap: 5 });
  npTitleBlock.appendChild(mkText("Đưa Nhau Đi Trốn", 22, "Medium", TXT_PRI, 1, null, -1.5));
  npTitleBlock.appendChild(mkText("Đen Vâu ft. Linh Cáo", 14, "Regular", TXT_SEC, 0.85));
  npBody.appendChild(npTitleBlock);
  npTitleBlock.layoutSizingHorizontal = "FILL";

  // Hairline 2px Progress Bar
  const scrubCol = mkAuto("VERTICAL", { name: "MinimalScrubber", gap: 8 });
  const scrubTrack = mkAuto("HORIZONTAL", { name: "Track", radius: 99 });
  scrubTrack.resize(356, 2.5);
  scrubTrack.fills = [solid(255, 255, 255, 0.12)];
  const scrubActive = figma.createRectangle();
  scrubActive.resize(142, 2.5);
  scrubActive.cornerRadius = 99;
  scrubActive.fills = [solid(245, 247, 250, 0.92)];
  scrubTrack.appendChild(scrubActive);
  scrubCol.appendChild(scrubTrack);
  scrubTrack.layoutSizingHorizontal = "FILL";
  const timeRow = mkAuto("HORIZONTAL", { name: "Times" });
  timeRow.primaryAxisAlignItems = "SPACE_BETWEEN";
  timeRow.appendChild(mkText("1:14", 11, "Regular", TXT_MUT));
  timeRow.appendChild(mkText("Offline · 0ms", 11, "Medium", ACC_ICE, 0.85));
  timeRow.appendChild(mkText("3:13", 11, "Regular", TXT_MUT));
  scrubCol.appendChild(timeRow);
  timeRow.layoutSizingHorizontal = "FILL";
  npBody.appendChild(scrubCol);
  scrubCol.layoutSizingHorizontal = "FILL";

  // Minimal Stroke Transport + Frosted Glass Play Orb
  const trans = mkAuto("HORIZONTAL", { name: "MinimalTransport" });
  trans.primaryAxisAlignItems = "SPACE_BETWEEN";
  trans.counterAxisAlignItems = "CENTER";
  trans.appendChild(mkIcon(SVGS.shuffle("#9AA1AD"), 18, 18, "icon/shuffle"));
  trans.appendChild(mkIcon(SVGS.skipBack("#F5F7FA"), 22, 22, "icon/prev"));
  const glassPlayOrb = mkAuto("HORIZONTAL", { name: "FrostedPlayOrb", px: 22, py: 22, radius: 999 });
  applyGlass(glassPlayOrb, 0.12, 0.2, 28);
  glassPlayOrb.appendChild(mkIcon(SVGS.pause("#F5F7FA"), 20, 20, "icon/pause"));
  trans.appendChild(glassPlayOrb);
  trans.appendChild(mkIcon(SVGS.skipFwd("#F5F7FA"), 22, 22, "icon/next"));
  trans.appendChild(mkIcon(SVGS.repeat("#626976"), 18, 18, "icon/repeat"));
  npBody.appendChild(trans);
  trans.layoutSizingHorizontal = "FILL";

  // Subtle Frosted Glass Lyrics Peek Pill
  const lyrPeek = mkAuto("HORIZONTAL", { name: "GlassLyricsPeek", px: 16, py: 13, radius: 18 });
  lyrPeek.primaryAxisAlignItems = "SPACE_BETWEEN";
  lyrPeek.counterAxisAlignItems = "CENTER";
  applyGlass(lyrPeek, 0.055, 0.09, 26);
  lyrPeek.appendChild(mkText("♪  Anh ơi đi trốn với em...", 13, "Regular", TXT_PRI, 0.88));
  lyrPeek.appendChild(mkText("Lời nhạc", 11, "Medium", TXT_SEC));
  npBody.appendChild(lyrPeek);
  lyrPeek.layoutSizingHorizontal = "FILL";

  npTop.appendChild(npBody);
  npBody.layoutSizingHorizontal = "FILL";
  sNow.appendChild(npTop);
  npTop.layoutSizingHorizontal = "FILL";
  sNow.appendChild(mkGestureBar());

  // ==================== SCREEN 3: WHISPER GLASS KARAOKE LYRICS ====================
  const sLyr = prepScreen("Android — Lời karaoke", 2544, [36, 30, 32]);
  const klTop = mkAuto("VERTICAL", { name: "KaraokeContent", gap: 22 });
  klTop.appendChild(mkStatusBar());
  const klBody = mkAuto("VERTICAL", { name: "KaraokeStage", gap: 28, px: 28 });

  const klHdr = mkAuto("HORIZONTAL", { name: "TrackHeader", gap: 12 });
  klHdr.primaryAxisAlignItems = "SPACE_BETWEEN";
  klHdr.counterAxisAlignItems = "CENTER";
  const klLeft = mkAuto("HORIZONTAL", { name: "LeftTrack", gap: 12 });
  klLeft.counterAxisAlignItems = "CENTER";
  klLeft.appendChild(mkMinimalArt(42, [84, 62, 46], [26, 23, 28], "", 10));
  const klMeta = mkAuto("VERTICAL", { name: "Meta", gap: 2 });
  klMeta.appendChild(mkText("Đưa Nhau Đi Trốn", 14, "Medium", TXT_PRI));
  klMeta.appendChild(mkText("Đen Vâu ft. Linh Cáo", 12, "Regular", TXT_SEC, 0.8));
  klLeft.appendChild(klMeta);
  klHdr.appendChild(klLeft);

  // Ultra-faded Frosted Glass "Thu nhỏ" pill (opacity 0.34 + blur 28px, no sync offset controls!)
  const frostedMin = mkAuto("HORIZONTAL", { name: "FrostedMinimizePill", gap: 5, px: 12, py: 7, radius: 999 });
  frostedMin.counterAxisAlignItems = "CENTER";
  applyGlass(frostedMin, 0.06, 0.11, 28);
  frostedMin.opacity = 0.34;
  frostedMin.appendChild(mkIcon(SVGS.minimize("#F5F7FA"), 12, 12, "icon/minimize"));
  frostedMin.appendChild(mkText("Thu nhỏ", 11, "Medium", TXT_PRI));
  klHdr.appendChild(frostedMin);
  klBody.appendChild(klHdr);
  klHdr.layoutSizingHorizontal = "FILL";

  // Airy Minimal Karaoke Typography
  const lyricsCol = mkAuto("VERTICAL", { name: "MinimalLyricsStream", gap: 22, py: 16 });
  for (const [lineText, isCurrent] of [
    ["Bố em hút rất nhiều thuốc", false],
    ["Mẹ em khóc mắt lệ nhoà", false],
    ["Anh ơi đi trốn với em", true],
    ["Mình đi đến nơi có biển bạc núi xanh", false],
    ["Chạy con xe anh chở em tròng trành", false],
    ["Mình phóng tầm mắt ngắm chân trời mới toanh", false],
  ]) {
    const ln = mkText(
      lineText,
      isCurrent ? 25 : 20,
      isCurrent ? "Semi Bold" : "Regular",
      TXT_PRI,
      1,
      356,
      -1
    );
    ln.opacity = isCurrent ? 1 : 0.26;
    lyricsCol.appendChild(ln);
  }
  klBody.appendChild(lyricsCol);
  lyricsCol.layoutSizingHorizontal = "FILL";

  // Floating Minimal Glass Control Pill at Bottom
  const klFoot = mkAuto("VERTICAL", { name: "GlassBottomControls", gap: 14, px: 28, pb: 8 });
  klFoot.counterAxisAlignItems = "CENTER";
  const glassTransportPill = mkAuto("HORIZONTAL", { name: "FloatingControlCapsule", gap: 34, px: 28, py: 12, radius: 999 });
  glassTransportPill.counterAxisAlignItems = "CENTER";
  applyDarkGlass(glassTransportPill, 0.52, 0.1, 28);
  glassTransportPill.appendChild(mkIcon(SVGS.skipBack("#F5F7FA"), 20, 20, "icon/prev"));
  glassTransportPill.appendChild(mkIcon(SVGS.pause("#F5F7FA"), 20, 20, "icon/pause"));
  glassTransportPill.appendChild(mkIcon(SVGS.skipFwd("#F5F7FA"), 20, 20, "icon/next"));
  klFoot.appendChild(glassTransportPill);
  klFoot.appendChild(mkGestureBar());

  klTop.appendChild(klBody);
  klBody.layoutSizingHorizontal = "FILL";
  sLyr.appendChild(klTop);
  klTop.layoutSizingHorizontal = "FILL";
  sLyr.appendChild(klFoot);
  klFoot.layoutSizingHorizontal = "FILL";

  // ==================== SCREEN 4: MINIMAL 1-CHAR OMNIBOX SEARCH ====================
  const sSearch = prepScreen("Android — Tìm kiếm", 2996, [20, 25, 34]);
  const srTop = mkAuto("VERTICAL", { name: "SearchContent", gap: 16 });
  srTop.appendChild(mkStatusBar());
  const srBody = mkAuto("VERTICAL", { name: "Body", gap: 16, px: 24 });
  srBody.appendChild(mkText("Tìm kiếm", 22, "Medium", TXT_PRI, 1, null, -1.5));

  // Frosted Glass Search Capsule ("đ")
  const omniGlass = mkAuto("HORIZONTAL", { name: "FrostedOmnibox", gap: 10, px: 16, py: 12, radius: 999 });
  omniGlass.primaryAxisAlignItems = "SPACE_BETWEEN";
  omniGlass.counterAxisAlignItems = "CENTER";
  applyGlass(omniGlass, 0.07, 0.15, 26);
  const omniLeft = mkAuto("HORIZONTAL", { name: "QueryLeft", gap: 10 });
  omniLeft.counterAxisAlignItems = "CENTER";
  omniLeft.appendChild(mkIcon(SVGS.search("#F5F7FA"), 16, 16, "icon/search"));
  omniLeft.appendChild(mkText("đ|", 15, "Medium", TXT_PRI));
  omniGlass.appendChild(omniLeft);
  omniGlass.appendChild(mkText("Chỉ bản gốc", 11, "Regular", ACC_ICE, 0.9));
  srBody.appendChild(omniGlass);
  omniGlass.layoutSizingHorizontal = "FILL";

  // Whisper Glass Instant Suggestions Sheet
  const dropGlass = mkAuto("VERTICAL", { name: "GlassSuggestSheet", gap: 10, px: 14, py: 14, radius: 20 });
  applyGlass(dropGlass, 0.045, 0.09, 28);
  dropGlass.appendChild(mkText("Gợi ý tức thì", 11, "Medium", TXT_MUT));
  for (const kw of ["đưa nhau đi trốn · đen vâu", "đừng làm trái tim anh đau · sơn tùng m-tp"]) {
    const kwRow = mkAuto("HORIZONTAL", { name: "KeywordRow", gap: 10, py: 3 });
    kwRow.counterAxisAlignItems = "CENTER";
    kwRow.appendChild(mkIcon(SVGS.search("#626976"), 13, 13, "icon/kw"));
    kwRow.appendChild(mkText(kw, 13, "Regular", TXT_PRI, 0.9));
    dropGlass.appendChild(kwRow);
  }
  const sRow1 = compTrackRow.createInstance();
  sRow1.setProperties({ [propRowTitle]: "Đưa Nhau Đi Trốn", [propRowSub]: "Đen Vâu · Bản gốc 3:13" });
  const sRow2 = compTrackRow.createInstance();
  sRow2.setProperties({ [propRowTitle]: "Đừng Làm Trái Tim Anh Đau", [propRowSub]: "Sơn Tùng M-TP · Bản gốc 4:39" });
  dropGlass.appendChild(sRow1);
  dropGlass.appendChild(sRow2);
  sRow1.layoutSizingHorizontal = "FILL";
  sRow2.layoutSizingHorizontal = "FILL";
  srBody.appendChild(dropGlass);
  dropGlass.layoutSizingHorizontal = "FILL";

  // Minimal Monochrome Glass Genre Pills (No loud rainbow blocks!)
  srBody.appendChild(mkText("Khám phá theo tâm trạng", 14, "Medium", TXT_PRI));
  const catGrid = mkAuto("VERTICAL", { name: "GlassMoodGrid", gap: 10 });
  for (const pair of [
    ["Thịnh hành VN", "Indie Đêm Khuya"],
    ["V-Pop Tuyển Chọn", "Acoustic & Lofi"],
  ]) {
    const cr = mkAuto("HORIZONTAL", { name: "MoodRow", gap: 10 });
    for (const cName of pair) {
      const cBox = mkAuto("VERTICAL", { name: `Mood/${cName}`, px: 14, py: 14, radius: 16 });
      cBox.resize(177, 58);
      cBox.primaryAxisSizingMode = "FIXED";
      cBox.counterAxisSizingMode = "FIXED";
      cBox.primaryAxisAlignItems = "CENTER";
      applyGlass(cBox, 0.04, 0.08, 22);
      cBox.appendChild(mkText(cName, 13, "Medium", TXT_PRI, 0.92));
      cr.appendChild(cBox);
    }
    catGrid.appendChild(cr);
  }
  srBody.appendChild(catGrid);

  srTop.appendChild(srBody);
  srBody.layoutSizingHorizontal = "FILL";
  sSearch.appendChild(srTop);
  srTop.layoutSizingHorizontal = "FILL";
  const searchDock = mkFloatingGlassDock();
  sSearch.appendChild(searchDock);
  searchDock.layoutSizingHorizontal = "FILL";

  // ==================== SCREEN 5: MINIMAL VAULT LIBRARY ====================
  const sLib = prepScreen("Android — Thư viện", 3448, [20, 30, 32]);
  const lbTop = mkAuto("VERTICAL", { name: "LibraryContent", gap: 16 });
  lbTop.appendChild(mkStatusBar());
  const lbBody = mkAuto("VERTICAL", { name: "Body", gap: 16, px: 24 });

  const lbHdr = mkAuto("HORIZONTAL", { name: "HeaderRow" });
  lbHdr.primaryAxisAlignItems = "SPACE_BETWEEN";
  lbHdr.counterAxisAlignItems = "CENTER";
  lbHdr.appendChild(mkText("Thư viện", 22, "Medium", TXT_PRI, 1, null, -1.5));
  const vaultPill = mkAuto("HORIZONTAL", { name: "GlassVaultBadge", gap: 6, px: 11, py: 5, radius: 999 });
  vaultPill.counterAxisAlignItems = "CENTER";
  applyGlass(vaultPill, 0.055, 0.12, 22);
  vaultPill.appendChild(mkIcon(SVGS.shield("#6EE7B7"), 13, 13, "icon/shield"));
  vaultPill.appendChild(mkText("AES-256 Vault", 11, "Medium", ACC_ICE, 0.92));
  lbHdr.appendChild(vaultPill);
  lbBody.appendChild(lbHdr);
  lbHdr.layoutSizingHorizontal = "FILL";

  const lbChips = mkAuto("HORIZONTAL", { name: "LibChips", gap: 8 });
  lbChips.appendChild(mkGlassChip("Bộ sưu tập", true));
  lbChips.appendChild(mkGlassChip("Offline"));
  lbChips.appendChild(mkGlassChip("Yêu thích"));
  lbBody.appendChild(lbChips);

  const colStack = mkAuto("VERTICAL", { name: "MinimalCollections", gap: 8 });
  for (const [cTitle, cSub, c1, c2] of [
    ["Bảng xếp hạng thịnh hành", "Việt Nam · 20 bài hát", [52, 42, 56], [24, 24, 32]],
    ["Đài Phát Hợp Gu", "Cá nhân hóa · 18 bài hát", [34, 54, 48], [22, 28, 32]],
    ["Bài hát đã thích", "MongoDB Encrypted · 24 bài", [38, 42, 62], [22, 24, 34]],
    ["Đã tải Offline", "Phát 0ms không cần mạng · 12 bài", [32, 52, 52], [20, 26, 30]],
  ]) {
    const colRow = mkAuto("HORIZONTAL", { name: `Collection/${cTitle}`, gap: 14, px: 10, py: 9, radius: 16 });
    colRow.counterAxisAlignItems = "CENTER";
    applyGlass(colRow, 0.038, 0.075, 22);
    colRow.appendChild(mkMinimalArt(44, c1, c2, "", 11));
    const cm = mkAuto("VERTICAL", { name: "ColMeta", gap: 3 });
    cm.appendChild(mkText(cTitle, 13, "Medium", TXT_PRI));
    cm.appendChild(mkText(cSub, 11, "Regular", TXT_SEC, 0.82));
    colRow.appendChild(cm);
    cm.layoutSizingHorizontal = "FILL";
    colStack.appendChild(colRow);
    colRow.layoutSizingHorizontal = "FILL";
  }
  lbBody.appendChild(colStack);
  colStack.layoutSizingHorizontal = "FILL";

  lbBody.appendChild(mkText("Lưu sẵn trên thiết bị", 13, "Medium", TXT_SEC));
  const off1 = compTrackRow.createInstance();
  off1.setProperties({ [propRowTitle]: "Đưa Nhau Đi Trốn", [propRowSub]: "Đen Vâu · Offline 0ms" });
  const off2 = compTrackRow.createInstance();
  off2.setProperties({ [propRowTitle]: "Kẻ Say Tình", [propRowSub]: "Quốc Thiên · Offline 0ms" });
  lbBody.appendChild(off1);
  lbBody.appendChild(off2);
  off1.layoutSizingHorizontal = "FILL";
  off2.layoutSizingHorizontal = "FILL";

  lbTop.appendChild(lbBody);
  lbBody.layoutSizingHorizontal = "FILL";
  sLib.appendChild(lbTop);
  lbTop.layoutSizingHorizontal = "FILL";
  const libDock = mkFloatingGlassDock();
  sLib.appendChild(libDock);
  libDock.layoutSizingHorizontal = "FILL";

  figma.viewport.scrollAndZoomIntoView([sHome, sNow, sLyr, sSearch, sLib]);
  console.log("✨ AuraWave Android v2.3 Minimal × Whisper Glass — Đã dựng xong 5 màn hình!");
})();
