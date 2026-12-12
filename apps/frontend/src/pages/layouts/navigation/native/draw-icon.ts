/** Icons are drawn for the native side at the phone's 3x scale. */
const SCALE = 3;
const ICON_POINTS = 24;
const AVATAR_POINTS = 32;

// Drawn icons, by what they were drawn from: a search sends the same ones again.
const drawnIcons = new Map<string, Promise<string>>();

function drawOnce(key: string, draw: () => Promise<string>) {
  const known = drawnIcons.get(key);
  if (known) return known;
  const drawn = draw();
  drawnIcons.set(key, drawn);
  drawn.catch(() => drawnIcons.delete(key));
  return drawn;
}

function createCanvas(size: number) {
  const canvas = document.createElement("canvas");
  canvas.width = size;
  canvas.height = size;
  const context = canvas.getContext("2d", { willReadFrequently: true });
  if (!context) throw new Error("No canvas to draw the icon on");
  return { canvas, context };
}

const toBase64Png = (canvas: HTMLCanvasElement) =>
  canvas.toDataURL("image/png").slice("data:image/png;base64,".length);

async function loadImage(src: string) {
  const image = new Image();
  image.src = src;
  await image.decode();
  return image;
}

/** An image of an SVG, `size` pixels wide, with `color` for its `currentColor`. */
function loadSvg(svg: SVGSVGElement, size: number, color: string) {
  const copy = svg.cloneNode(true) as SVGSVGElement;
  copy.setAttribute("xmlns", "http://www.w3.org/2000/svg");
  copy.setAttribute("width", String(size));
  copy.setAttribute("height", String(size));
  copy.removeAttribute("class");
  copy.style.color = color;
  // An SVG drawn as an image loads nothing else; `drawAvatar` draws these itself.
  copy.querySelectorAll("image").forEach((image) => image.remove());
  const markup = new XMLSerializer().serializeToString(copy);
  return loadImage(`data:image/svg+xml;charset=utf-8,${encodeURIComponent(markup)}`);
}

/**
 * Draws the SVG in `element` as a base64 PNG, in black: the native side uses it as a
 * template, and tints it.
 */
export function drawIcon(element: Element): Promise<string> {
  return drawOnce(element.innerHTML, async () => {
    const svg = element.querySelector("svg");
    if (!svg) throw new Error("The icon is not an SVG");
    const size = ICON_POINTS * SCALE;
    const { canvas, context } = createCanvas(size);
    context.drawImage(await loadSvg(svg, size, "#000"), 0, 0, size, size);
    return toBase64Png(canvas);
  });
}

/**
 * Draws the `ProfileAvatar` in `element` as a base64 PNG, in its own colours. It is
 * either an SVG, with a portrait under its lines or on a filled circle, or one cell of
 * an atlas image with the eyes as separate elements.
 */
export function drawAvatar(element: Element): Promise<string> {
  const root = element.firstElementChild;
  if (!root) return Promise.reject(new Error("There is no avatar to draw"));
  const { backgroundColor, color } = getComputedStyle(root);
  return drawOnce([backgroundColor, color, element.innerHTML].join(), async () => {
    const size = AVATAR_POINTS * SCALE;
    const { canvas, context } = createCanvas(size);
    context.fillStyle = backgroundColor;
    context.fillRect(0, 0, size, size);

    const svg = element.querySelector("svg");
    if (svg) {
      const portrait = svg.querySelector("image")?.getAttribute("href");
      if (portrait) {
        const { x, y, width, height } = svg.viewBox.baseVal;
        context.drawImage(await loadImage(portrait), x, y, width, height, 0, 0, size, size);
      }
      // An icon takes 3/5 of its circle, as in ProfileAvatar.
      const inset = portrait ? 0 : size / 5;
      const lines = await loadSvg(svg, size, color);
      context.drawImage(lines, inset, inset, size - inset * 2, size - inset * 2);
    } else {
      await drawAtlasCell(context, element, size);
      drawEyes(context, element, size);
    }
    return toBase64Png(canvas);
  });
}

/** The cell that `background-size` (n×100%) and `background-position` show. */
async function drawAtlasCell(context: CanvasRenderingContext2D, element: Element, size: number) {
  const sprite = Array.from(element.querySelectorAll("*"), (child) => getComputedStyle(child)).find(
    (style) => style.backgroundImage.startsWith("url("),
  );
  const url = sprite && /url\("?(.*?)"?\)/.exec(sprite.backgroundImage)?.[1];
  if (!url) throw new Error("The avatar has no image");
  const percentages = (value: string) => value.split(" ").map((part) => parseFloat(part) / 100);
  const [columns, rows] = percentages(sprite.backgroundSize);
  const [x, y] = percentages(sprite.backgroundPosition);
  const atlas = await loadImage(url);
  const width = atlas.naturalWidth / columns;
  const height = atlas.naturalHeight / rows;
  const left = x * (atlas.naturalWidth - width);
  const top = y * (atlas.naturalHeight - height);
  context.drawImage(atlas, left, top, width, height, 0, 0, size, size);
}

/** Dots, at this size, where the avatar's animated eyes are. */
function drawEyes(context: CanvasRenderingContext2D, element: Element, size: number) {
  context.fillStyle = "#242322";
  element.querySelectorAll<HTMLElement>('[class*="eye-position"]').forEach(({ style }) => {
    const x = (parseFloat(style.left) / 100) * size;
    const y = (parseFloat(style.top) / 100) * size;
    context.beginPath();
    context.ellipse(x, y, size * 0.025, size * 0.04, 0, 0, Math.PI * 2);
    context.fill();
  });
}

/** A CSS colour as the #rrggbbaa that the native side reads. */
export function toHexColor(color: string): string {
  const { context } = createCanvas(1);
  context.fillStyle = color;
  context.fillRect(0, 0, 1, 1);
  const channels = Array.from(context.getImageData(0, 0, 1, 1).data);
  return `#${channels.map((channel) => channel.toString(16).padStart(2, "0")).join("")}`;
}
