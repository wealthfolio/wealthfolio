/**
 * Client-side normalization of a user-picked image into what the backend
 * accepts for an uploaded image (≤ 150 KB):
 * - logo: a square PNG of at most 256 px, the source fitted inside it;
 * - cover: a 1400×580 JPEG (700×290 if that is too large), the source
 *   cropped to fill it, as bundled goal covers are.
 *
 * Pure DOM (Image + canvas); no React, no adapters.
 */

export const LOGO_ACCEPT =
  "image/png,image/jpeg,image/webp,image/svg+xml,.png,.jpg,.jpeg,.webp,.svg";
export const LOGO_MAX_INPUT_BYTES = 10 * 1024 * 1024;
export const LOGO_MAX_OUTPUT_BYTES = 150 * 1024;
export const LOGO_SIZES = [256, 128] as const;
/** Cover sizes tried in order, each at the JPEG qualities below. */
export const COVER_SIZES = [
  { width: 1400, height: 580 },
  { width: 700, height: 290 },
] as const;
export const COVER_JPEG_QUALITIES = [0.85, 0.7] as const;

export type ImageNormalizeMode = "logo" | "cover";

const SUPPORTED_TYPES = new Set(["image/png", "image/jpeg", "image/webp", "image/svg+xml"]);
const SNIFF_BYTES = 1024;

export type LogoImageErrorCode =
  | "unsupported_type"
  | "too_large_input"
  | "decode_failed"
  | "encode_failed"
  | "too_large_output";

export class LogoImageError extends Error {
  constructor(
    readonly code: LogoImageErrorCode,
    message?: string,
  ) {
    super(message ?? code);
    this.name = "LogoImageError";
  }
}

export interface NormalizedLogoImage {
  mimeType: string;
  blob: Blob;
  width: number;
  height: number;
  dataBase64: string;
  dataUri: string;
}

export interface ContainRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

/**
 * Fit a `srcWidth×srcHeight` image inside a `size×size` square, preserving
 * aspect ratio and centring it. Small sources are upscaled.
 */
export function computeContainRect(srcWidth: number, srcHeight: number, size: number): ContainRect {
  const scale = size / Math.max(srcWidth, srcHeight);
  const width = Math.max(1, Math.round(srcWidth * scale));
  const height = Math.max(1, Math.round(srcHeight * scale));
  return { x: (size - width) / 2, y: (size - height) / 2, width, height };
}

/**
 * Scale a `srcWidth×srcHeight` image to cover a `width×height` frame,
 * preserving aspect ratio and centring it; the overflow is cropped.
 */
export function computeCoverRect(
  srcWidth: number,
  srcHeight: number,
  width: number,
  height: number,
): ContainRect {
  const scale = Math.max(width / srcWidth, height / srcHeight);
  const drawWidth = Math.max(1, Math.round(srcWidth * scale));
  const drawHeight = Math.max(1, Math.round(srcHeight * scale));
  return {
    x: (width - drawWidth) / 2,
    y: (height - drawHeight) / 2,
    width: drawWidth,
    height: drawHeight,
  };
}

/**
 * Detect a supported image type from the leading bytes. Drag-drop and some
 * Android pickers deliver files with an empty `type`.
 */
export function sniffImageType(bytes: Uint8Array): string | null {
  const startsWith = (signature: number[], offset = 0) =>
    signature.every((byte, index) => bytes[offset + index] === byte);

  if (startsWith([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])) return "image/png";
  if (startsWith([0xff, 0xd8, 0xff])) return "image/jpeg";
  if (startsWith([0x52, 0x49, 0x46, 0x46]) && startsWith([0x57, 0x45, 0x42, 0x50], 8)) {
    return "image/webp";
  }

  const text = new TextDecoder("utf-8", { fatal: false }).decode(bytes.subarray(0, SNIFF_BYTES));
  if (/<svg[\s>]/i.test(text)) return "image/svg+xml";

  return null;
}

/** Chunked base64 encoding (avoids call-stack limits on large buffers). */
export async function blobToBase64(blob: Blob): Promise<string> {
  const bytes = new Uint8Array(await blob.arrayBuffer());
  let binary = "";
  const chunkSize = 0x8000;
  for (let offset = 0; offset < bytes.length; offset += chunkSize) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + chunkSize));
  }
  return btoa(binary);
}

async function detectType(file: Blob): Promise<string | null> {
  if (SUPPORTED_TYPES.has(file.type)) return file.type;
  const head = new Uint8Array(await file.slice(0, SNIFF_BYTES).arrayBuffer());
  return sniffImageType(head);
}

function loadImage(url: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const image = new Image();
    image.onload = () => resolve(image);
    image.onerror = () => reject(new LogoImageError("decode_failed"));
    image.src = url;
  });
}

function canvasToBlob(
  canvas: HTMLCanvasElement,
  type: string,
  quality?: number,
): Promise<Blob | null> {
  return new Promise((resolve) => canvas.toBlob(resolve, type, quality));
}

interface RenderAttempt {
  width: number;
  height: number;
  mimeType: string;
  quality?: number;
}

function renderAttempts(mode: ImageNormalizeMode): RenderAttempt[] {
  if (mode === "logo") {
    return LOGO_SIZES.map((size) => ({ width: size, height: size, mimeType: "image/png" }));
  }
  return COVER_SIZES.flatMap(({ width, height }) =>
    COVER_JPEG_QUALITIES.map((quality) => ({ width, height, mimeType: "image/jpeg", quality })),
  );
}

export function normalizeLogoImage(file: Blob): Promise<NormalizedLogoImage> {
  return normalizeEntityImage(file, "logo");
}

export function normalizeCoverImage(file: Blob): Promise<NormalizedLogoImage> {
  return normalizeEntityImage(file, "cover");
}

export async function normalizeEntityImage(
  file: Blob,
  mode: ImageNormalizeMode,
): Promise<NormalizedLogoImage> {
  if (file.size > LOGO_MAX_INPUT_BYTES) {
    throw new LogoImageError("too_large_input");
  }

  const type = await detectType(file);
  if (!type) {
    throw new LogoImageError("unsupported_type");
  }

  const objectUrl = URL.createObjectURL(file);
  try {
    const image = await loadImage(objectUrl);

    let srcWidth = image.naturalWidth;
    let srcHeight = image.naturalHeight;
    if (!srcWidth || !srcHeight) {
      // SVGs without intrinsic dimensions report 0×0; render them square.
      if (type !== "image/svg+xml") throw new LogoImageError("decode_failed");
      srcWidth = srcHeight = LOGO_SIZES[0];
    }

    for (const attempt of renderAttempts(mode)) {
      const canvas = document.createElement("canvas");
      canvas.width = attempt.width;
      canvas.height = attempt.height;
      const context = canvas.getContext("2d");
      if (!context) throw new LogoImageError("encode_failed");

      context.imageSmoothingEnabled = true;
      context.imageSmoothingQuality = "high";
      if (mode === "cover") {
        // JPEG has no alpha: transparent areas become white, not black.
        context.fillStyle = "#ffffff";
        context.fillRect(0, 0, attempt.width, attempt.height);
      } else {
        context.clearRect(0, 0, attempt.width, attempt.height);
      }
      const rect =
        mode === "cover"
          ? computeCoverRect(srcWidth, srcHeight, attempt.width, attempt.height)
          : computeContainRect(srcWidth, srcHeight, attempt.width);
      try {
        context.drawImage(image, rect.x, rect.y, rect.width, rect.height);
      } catch {
        throw new LogoImageError("decode_failed");
      }

      const blob = await canvasToBlob(canvas, attempt.mimeType, attempt.quality);
      if (!blob) throw new LogoImageError("encode_failed");
      if (blob.size > LOGO_MAX_OUTPUT_BYTES) continue;

      const dataBase64 = await blobToBase64(blob);
      return {
        mimeType: attempt.mimeType,
        blob,
        width: attempt.width,
        height: attempt.height,
        dataBase64,
        dataUri: `data:${attempt.mimeType};base64,${dataBase64}`,
      };
    }

    throw new LogoImageError("too_large_output");
  } finally {
    URL.revokeObjectURL(objectUrl);
  }
}
