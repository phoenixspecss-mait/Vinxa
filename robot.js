let THREE;
let RoundedBoxGeometry;
let RoomEnvironment;
let generation = 0;

const colors = ["#ffb347", "#ff8a3d", "#ff5a5f", "#ff3d8b", "#ff5a5f", "#ff8a3d", "#ffb347"];
const stops = [0, .18, .34, .50, .66, .82, 1];
const modes = new Set(["idle", "listening", "processing", "quote"]);
let active;

const lerp = (start, end, progress) => start + (end - start) * progress;
const clamp = (value, minimum, maximum) => Math.max(minimum, Math.min(value, maximum));

function surface(color, roughness, metalness = 0, clearcoat = 0) {
  return new THREE.MeshPhysicalMaterial({ color, roughness, metalness, clearcoat, envMapIntensity: .9 });
}

function group(parent, x = 0, y = 0, z = 0) {
  const node = new THREE.Group();
  node.position.set(x, y, z);
  parent.add(node);
  return node;
}

function mesh(parent, geometry, material, x, y, z, shadow = true) {
  const object = new THREE.Mesh(geometry, material);
  object.position.set(x, y, z);
  object.castShadow = shadow;
  object.receiveShadow = shadow;
  parent.add(object);
  return object;
}

function box(parent, material, dimensions, position, radius = .06, shadow = true) {
  return mesh(parent, new RoundedBoxGeometry(...dimensions, 3, radius), material, ...position, shadow);
}

function round(parent, material, radius, height, x, y, z) {
  return mesh(parent, new THREE.CylinderGeometry(radius, radius, height, 32), material, x, y, z);
}

function shape(width, height, radius, path = new THREE.Shape()) {
  const x = width / 2;
  const y = height / 2;
  path.moveTo(-x + radius, -y);
  path.lineTo(x - radius, -y);
  path.quadraticCurveTo(x, -y, x, -y + radius);
  path.lineTo(x, y - radius);
  path.quadraticCurveTo(x, y, x - radius, y);
  path.lineTo(-x + radius, y);
  path.quadraticCurveTo(-x, y, -x, y - radius);
  path.lineTo(-x, -y + radius);
  path.quadraticCurveTo(-x, -y, -x + radius, -y);
  return path;
}

function makeTexture() {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 512;
  const context = canvas.getContext("2d");
  const texture = new THREE.CanvasTexture(canvas);
  texture.colorSpace = THREE.SRGBColorSpace;
  texture.anisotropy = 4;
  return { context, texture };
}

function makeRing(parent) {
  const { context, texture } = makeTexture();
  const gradient = context.createConicGradient(200 * Math.PI / 180 - Math.PI / 2, 256, 256);
  stops.forEach((stop, index) => gradient.addColorStop(stop, colors[index]));
  context.fillStyle = gradient;
  context.fillRect(0, 0, 512, 512);
  const frame = shape(1.70, 1.24, .24);
  frame.holes.push(shape(1.54, 1.08, .19, new THREE.Path()));
  const geometry = new THREE.ExtrudeGeometry(frame, {
    depth: .026, bevelEnabled: true, bevelSegments: 3, steps: 1, bevelSize: .015, bevelThickness: .013, curveSegments: 12,
  });
  const positions = geometry.attributes.position;
  const uv = geometry.attributes.uv;
  for (let index = 0; index < uv.count; index++) {
    uv.setXY(index, positions.getX(index) / 1.76 + .5, positions.getY(index) / 1.31 + .5);
  }
  const material = new THREE.MeshPhysicalMaterial({
    map: texture, emissive: "#ffffff", emissiveMap: texture, emissiveIntensity: .39, roughness: .27, clearcoat: .55,
  });
  mesh(parent, geometry, material, 0, 0, .528);
}

function makeRobot(scene) {
  const shell = surface("#eeebe6", .32, .04, .32);
  const ceramic = surface("#f8f6f2", .23, .02, .45);
  const dark = surface("#1b1b1f", .34, .20, .25);
  const black = surface("#0f0f12", .38, .10);
  const steel = surface("#343337", .43, .5);
  const plinth = surface("#2a2928", .70, .04);
  const copper = surface("#b18570", .35, .7);
  const led = new THREE.MeshStandardMaterial({ color: "#ff9c6c", emissive: "#ff814f", emissiveIntensity: .7 });
  const body = group(scene);
  const figure = group(body);
  const pedestal = group(body, 0, -1.70, 0);
  box(pedestal, plinth, [1.7, 1.6, 1.7], [0, 0, 0], .11);
  box(pedestal, dark, [1.63, .051, 1.63], [0, .774, 0], .045);
  box(pedestal, steel, [.31, .085, .017], [.47, .61, .837], .021);
  for (let index = 0; index < 5; index++) {
    box(pedestal, copper, [.017, .032, .014], [.375 + index * .034, .61, .851], .004, false);
  }

  const head = group(figure, 0, 1.77, 0);
  box(head, dark, [1.80, 1.25, .41], [0, .014, -.33], .22);
  box(head, ceramic, [1.92, 1.37, 1.03], [0, 0, -.03], .27);
  box(head, black, [1.81, 1.32, .17], [0, 0, .464], .25);
  makeRing(head);
  box(head, dark, [1.55, 1.10, .025], [0, 0, .54], .21);
  const face = makeTexture();
  const screen = new THREE.MeshBasicMaterial({ map: face.texture, toneMapped: false });
  const faceGeometry = new THREE.ShapeGeometry(shape(1.47, 1.015, .19), 24);
  const vertices = faceGeometry.attributes.position;
  for (let index = 0; index < vertices.count; index++) {
    faceGeometry.attributes.uv.setXY(index, vertices.getX(index) / 1.47 + .5, vertices.getY(index) / 1.015 + .5);
  }
  mesh(head, faceGeometry, screen, 0, 0, .566, false);

  for (let index = 0; index < 26; index++) {
    const row = Math.floor(index / 13);
    const x = -.64 + (index % 13) * .106;
    box(head, index % 4 === 0 ? copper : steel, [.047, .053 + (index % 4) * .036, .031], [x, .31 - row * .29, -.548], .009);
  }

  for (const side of [-1, 1]) {
    round(head, dark, .238, .17, side * .93, -.025, -.115).rotation.z = Math.PI / 2;
    round(head, shell, .191, .098, side * 1.035, -.025, -.115).rotation.z = Math.PI / 2;
    round(head, steel, .082, .013, side * 1.09, -.025, -.115).rotation.z = Math.PI / 2;
    const wire = new THREE.CatmullRomCurve3([
      new THREE.Vector3(side * 1.035, -.09, -.22),
      new THREE.Vector3(side * 1.09, -.32, -.31),
      new THREE.Vector3(side * .95, -.43, -.49),
      new THREE.Vector3(side * .73, -.38, -.54),
    ]);
    mesh(head, new THREE.TubeGeometry(wire, 18, .024, 8), dark, 0, 0, 0);
  }

  round(figure, black, .235, .26, 0, 1.05, -.02);
  round(figure, steel, .259, .065, 0, .97, -.02);
  round(figure, dark, .23, .045, 0, 1.15, -.02);

  box(figure, dark, [1.10, .91, .63], [0, .47, 0], .17);
  box(figure, shell, [1.06, .87, .61], [0, .50, .09], .18);
  box(figure, ceramic, [.88, .52, .14], [0, .59, .41], .105);
  box(figure, black, [.37, .085, .016], [-.105, .644, .492], .031);
  for (let index = 0; index < 3; index++) {
    box(figure, index === 0 ? led : steel, [.047, .024, .014], [-.218 + index * .063, .644, .503], .007, false);
  }
  for (let index = 0; index < 4; index++) {
    box(figure, steel, [.124, .015, .012], [.248, .677 - index * .036, .494], .005, false);
  }
  box(figure, dark, [.67, .22, .52], [0, .035, .009], .09);
  box(figure, ceramic, [.78, .30, .52], [0, -.13, .032], .105);
  box(figure, steel, [.19, .031, .016], [0, -.142, .301], .009);

  const shoulders = [];
  for (const side of [-1, 1]) {
    const arm = group(figure, side * .59, .72, 0);
    round(arm, dark, .179, .23, side * .018, -.05, 0).rotation.z = Math.PI / 2;
    box(arm, ceramic, [.32, .48, .39], [side * .074, -.25, 0], .11);
    const elbow = group(arm, side * .074, -.455, .008);
    round(elbow, black, .13, .207, 0, -.075, 0).rotation.z = Math.PI / 2;
    elbow.rotation.x = -.35;
    box(elbow, shell, [.277, .386, .335], [0, -.224, -.002], .085);
    box(elbow, dark, [.228, .124, .241], [0, -.456, -.012], .065);
    box(elbow, ceramic, [.238, .133, .238], [0, -.51, .015], .058);
    arm.rotation.z = side * .16;
    shoulders.push({ arm, side });

    const leg = group(figure, side * .255, -.204, .025);
    box(leg, dark, [.29, .39, .34], [0, -.168, -.036], .07);
    box(leg, shell, [.35, .327, .389], [0, -.307, -.018], .054);
    box(leg, dark, [.35, .123, .49], [0, -.614, .061], .046);
    box(leg, ceramic, [.391, .218, .56], [0, -.522, .073], .077);
  }

  return { body, figure, head, shoulders, face };
}

function paintFace(state, time) {
  const ctx = state.face.context;
  ctx.globalAlpha = 1;
  ctx.fillStyle = "#080809";
  ctx.fillRect(0, 0, 512, 512);
  const reflection = ctx.createLinearGradient(0, 0, 512, 512);
  reflection.addColorStop(0, "#1c1a1e");
  reflection.addColorStop(.49, "#0c0c10");
  reflection.addColorStop(1, "#060607");
  ctx.fillStyle = reflection;
  ctx.fillRect(0, 0, 512, 512);
  ctx.save();
  ctx.fillStyle = "#fff9ef";
  ctx.shadowColor = "#ffddbd";
  ctx.shadowBlur = 26;
  ctx.globalAlpha = state.alpha;
  if (state.mode === "quote") {
    ctx.textAlign = "center";
    ctx.font = '560px "Arial Black", Arial, sans-serif';
    ctx.fillText("“", 256, 423);
  } else if (state.mode === "processing") {
    for (let index = 0; index < 3; index++) {
      const hop = state.reduced ? 0 : Math.sin(time * 7.6 - index * .85) * 26;
      ctx.beginPath();
      ctx.ellipse(174 + index * 82, 266 + hop, 18, 22, 0, 0, Math.PI * 2);
      ctx.fill();
    }
  } else {
    if (time >= state.blinkAt + .17) state.blinkAt = time + 2.5 + Math.random() * 3;
    const blink = state.reduced || time < state.blinkAt ? 1 : Math.max(.085, 1 - Math.sin((time - state.blinkAt) / .17 * Math.PI));
    const drift = state.reduced ? 0 : state.px * 11;
    for (const [x, y] of [[196, 262], [316, 252]]) {
      if (state.mode === "listening") {
        for (let bar = -1; bar <= 1; bar++) {
          const height = (26 + state.level * (bar === 0 ? 116 : 77)) * blink;
          ctx.beginPath();
          ctx.roundRect(x + drift + bar * 20 - 6, y - height / 2, 12, height, 7);
          ctx.fill();
        }
      } else {
        ctx.beginPath();
        ctx.ellipse(x + drift, y, 25, 38 * blink, -.06, 0, Math.PI * 2);
        ctx.fill();
      }
    }
  }
  ctx.restore();
  state.face.texture.needsUpdate = true;
}

function resize(state) {
  const width = state.renderer.domElement.clientWidth || window.innerWidth;
  const height = state.renderer.domElement.clientHeight || window.innerHeight;
  state.renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
  state.renderer.setSize(width, height, false);
  state.width = width;
  state.height = height;
}

function visibleStage(width, height) {
  let visible;
  let largestArea = 0;
  for (const stage of document.querySelectorAll("[data-robot-stage]")) {
    const box = stage.getBoundingClientRect();
    const left = Math.max(0, box.left);
    const right = Math.min(width, box.right);
    const top = Math.max(0, box.top);
    const bottom = Math.min(height, box.bottom);
    if (right <= left || bottom <= top) continue;
    const area = (right - left) * (bottom - top);
    if (area > largestArea) {
      largestArea = area;
      visible = { kind: stage.dataset.robotStage, box, left, right, top, bottom };
    }
  }
  return visible;
}

function render(state, milliseconds) {
  if (active !== state) return;
  state.frame = window.requestAnimationFrame(next => render(state, next));
  const stage = visibleStage(state.width, state.height);
  if (!stage) {
    if (state.drewStage) {
      state.renderer.setScissorTest(false);
      state.renderer.clear();
      state.drewStage = false;
    }
    return;
  }

  const time = (milliseconds - state.origin) / 1000;
  const snap = state.reduced ? 1 : .08;
  state.scroll += (state.targetScroll - state.scroll) * snap;
  state.px += (state.tx - state.px) * .06;
  state.py += (state.ty - state.py) * .06;
  const x = clamp(state.scroll, 0, 1);
  const ease = x < .5 ? 4 * x ** 3 : 1 - (-2 * x + 2) ** 3 / 2;
  const hero = stage.kind === "intro";
  const aspect = stage.box.width / stage.box.height;
  const distance = hero ? Math.max(11.3, 5.6 / aspect) : Math.max(5.25, 5.2 / aspect);
  state.camera.aspect = aspect;
  state.camera.updateProjectionMatrix();
  state.camera.position.set(0, hero ? .86 : 1.89, distance);
  state.camera.lookAt(0, hero ? .05 : 1.60, 0);
  state.body.rotation.y = lerp(-.39, -.20, ease);
  state.figure.position.y = state.reduced ? 0 : Math.sin(time * 1.5) * .018;
  const motion = state.reduced ? 0 : 1;
  const listen = state.mode === "listening" ? -.085 : 0;
  state.head.rotation.set(
    lerp(.16, .04, ease) + motion * (Math.cos(time * 1.12) * .026 + state.py * .10),
    lerp(-.60, -.06, ease) + motion * (state.px * .15 + listen),
    lerp(.22, 0, ease) + motion * Math.sin(time * 1.25) * .037,
  );
  for (const { arm, side } of state.shoulders) {
    arm.rotation.x = motion * Math.sin(time * 1.3 + side) * .044;
    arm.rotation.z = side * (.16 + motion * Math.sin(time * .9) * .02);
  }

  state.level += (state.targetLevel - state.level) * .21;
  state.alpha = state.reduced ? 1 : Math.min(1, state.alpha + .05);
  if (time - state.faceAt > 1 / 30 || state.alpha < 1) {
    paintFace(state, time);
    state.faceAt = time;
  }
  const { renderer, height } = state;
  renderer.setScissorTest(false);
  renderer.clear();
  renderer.setViewport(stage.box.left, height - stage.box.bottom, stage.box.width, stage.box.height);
  renderer.setScissor(stage.left, height - stage.bottom, stage.right - stage.left, stage.bottom - stage.top);
  renderer.setScissorTest(true);
  renderer.render(state.scene, state.camera);
  state.drewStage = true;
}

export async function initRobot(canvas) {
  dispose();
  const ticket = generation;
  let renderer;
  try {
    const [core, boxGeometry, environmentGeometry] = await Promise.all([
      import("three"),
      import("three/addons/geometries/RoundedBoxGeometry.js"),
      import("three/addons/environments/RoomEnvironment.js"),
    ]);
    if (ticket !== generation || !canvas.isConnected) return false;
    THREE = core;
    RoundedBoxGeometry = boxGeometry.RoundedBoxGeometry;
    RoomEnvironment = environmentGeometry.RoomEnvironment;
    const gl = canvas.getContext("webgl2", { alpha: true, antialias: true });
    if (!gl) return false;
    renderer = new THREE.WebGLRenderer({ canvas, context: gl, alpha: true, antialias: true });
    renderer.autoClear = false;
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    renderer.toneMappingExposure = 1.05;
    renderer.outputColorSpace = THREE.SRGBColorSpace;
    renderer.shadowMap.enabled = true;
    renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    const scene = new THREE.Scene();
    const camera = new THREE.PerspectiveCamera(30, 1, .1, 70);
    const pmrem = new THREE.PMREMGenerator(renderer);
    const room = new RoomEnvironment();
    const environment = pmrem.fromScene(room, .04);
    scene.environment = environment.texture;
    room.dispose();
    pmrem.dispose();

    scene.add(new THREE.HemisphereLight("#fff6ee", "#d9d2c8", .7));
    const key = new THREE.DirectionalLight("#fff3e6", 1.7);
    key.position.set(-3, 5, 4);
    key.castShadow = true;
    key.shadow.camera.left = key.shadow.camera.bottom = -4;
    key.shadow.camera.right = key.shadow.camera.top = 4;
    key.shadow.mapSize.set(1024, 1024);
    key.shadow.bias = -.00035;
    key.shadow.normalBias = .024;
    scene.add(key);
    const rim = new THREE.DirectionalLight("#fff0e6", 1.2);
    rim.position.set(4, 2, -4);
    scene.add(rim);
    const fill = new THREE.PointLight("#ff9a6a", 2.2);
    fill.position.set(-3.2, 1.2, .6);
    scene.add(fill);
    const floor = mesh(scene, new THREE.PlaneGeometry(36, 36), new THREE.ShadowMaterial({ opacity: .18 }), 0, -2.506, 0, false);
    floor.rotation.x = -Math.PI / 2;
    floor.receiveShadow = true;

    const media = window.matchMedia("(prefers-reduced-motion: reduce)");
    const state = {
      renderer, scene, camera, environment, media, ...makeRobot(scene),
      mode: "idle", alpha: 1, level: 0, targetLevel: 0, faceAt: -1,
      scroll: 0, targetScroll: 0, px: 0, py: 0, tx: 0, ty: 0,
      drewStage: false, reduced: media.matches, origin: performance.now(), blinkAt: 3.2, frame: 0,
    };
    state.onResize = () => resize(state);
    state.onMotion = () => { state.reduced = media.matches; };
    state.onLost = event => {
      event.preventDefault();
      window.cancelAnimationFrame(state.frame);
      canvas.hidden = true;
    };
    state.onRestored = async () => {
      canvas.hidden = false;
      canvas.hidden = !await initRobot(canvas);
      setScroll(state.targetScroll);
      setMode(state.mode);
      setLevel(state.targetLevel);
    };
    active = state;
    window.addEventListener("resize", state.onResize);
    media.addEventListener("change", state.onMotion);
    canvas.addEventListener("webglcontextlost", state.onLost);
    canvas.addEventListener("webglcontextrestored", state.onRestored);
    resize(state);
    state.frame = window.requestAnimationFrame(now => render(state, now));
    return true;
  } catch {
    if (active?.renderer === renderer) dispose();
    else renderer?.dispose();
    return false;
  }
}

export function setScroll(progress) {
  if (active) active.targetScroll = clamp(progress, 0, 2);
}

export function setMode(mode) {
  if (active && modes.has(mode) && active.mode !== mode) {
    active.mode = mode;
    active.alpha = .06;
    active.faceAt = -1;
  }
}

export function setLevel(level) {
  if (active) active.targetLevel = clamp(level, 0, 1);
}

export function setPointer(x, y) {
  if (active) {
    active.tx = clamp(x, -1, 1);
    active.ty = clamp(y, -1, 1);
  }
}

export function dispose() {
  generation += 1;
  const state = active;
  if (!state) return;
  active = undefined;
  window.cancelAnimationFrame(state.frame);
  window.removeEventListener("resize", state.onResize);
  state.media.removeEventListener("change", state.onMotion);
  const canvas = state.renderer.domElement;
  canvas.removeEventListener("webglcontextlost", state.onLost);
  canvas.removeEventListener("webglcontextrestored", state.onRestored);
  const disposable = new Set();
  state.scene.traverse(node => {
    if (node.geometry) disposable.add(node.geometry);
    for (const material of [].concat(node.material || [])) {
      if (material.map) disposable.add(material.map);
      if (material.emissiveMap) disposable.add(material.emissiveMap);
      disposable.add(material);
    }
    if (node.shadow?.map) disposable.add(node.shadow.map);
  });
  disposable.add(state.environment);
  disposable.forEach(item => item.dispose());
  state.renderer.dispose();
}
