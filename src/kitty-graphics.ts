/**
 * Kitty graphics protocol support.
 *
 * Kitty sends images as APC sequences (`ESC _ G <control> ; <payload> ESC \`).
 * xterm.js has no APC handler and no first-party graphics addon, so the stream
 * is filtered here before it reaches xterm: the escape sequences are consumed,
 * the image is decoded into a canvas (or an `<img>` for PNG data), and the
 * visible text is written unchanged. Placements are anchored with xterm
 * markers so they scroll with the buffer and are re-positioned by a DOM layer
 * laid over the terminal.
 *
 * Supported: direct transmission (base64 RGB/RGBA/PNG), chunked transmission
 * (`m=1`), transmit + display (`a=T`), placement (`a=p`), deletion (`a=d`),
 * querying support (`a=q`) and the placement keys `c`/`r`/`x`/`y`/`X`/`Y`/`z`/
 * `C`/`p`. File and shared-memory transmission are deliberately not supported
 * (a terminal escape sequence must not be able to read arbitrary local files);
 * they are answered with `ENOTSUP`.
 */

import type { Terminal } from "@xterm/xterm";

/** Largest decoded image accepted, in pixels (16 megapixels). */
const MAX_IMAGE_PIXELS = 16 * 1024 * 1024;
/** Largest base64 payload accepted before decoding, in characters. */
const MAX_PAYLOAD_LENGTH = 48 * 1024 * 1024;
/** Number of images kept alive; oldest images are evicted beyond this. */
const MAX_IMAGES = 64;
/** Fallback cell metrics before the terminal has been laid out. */
const FALLBACK_CELL = { width: 8, height: 16 };
/** Max characters buffered while waiting for an APC terminator. */
const MAX_PENDING = MAX_PAYLOAD_LENGTH + 64 * 1024;

export interface KittyPlacementSpec {
  placementId?: number;
  /** Number of columns to scale the image to. */
  columns?: number;
  /** Number of rows to scale the image to. */
  rows?: number;
  /** Pixel offset from the image origin. */
  pixelX: number;
  pixelY: number;
  /** Cell offset from the cursor position. */
  cellX: number;
  cellY: number;
  z: number;
  /** `C=1`: leave the cursor where it is after displaying the image. */
  noCursorMove: boolean;
}

export interface KittyTransmission {
  id?: number;
  number?: number;
  /** 24 = RGB, 32 = RGBA, 100 = PNG. */
  format: number;
  width?: number;
  height?: number;
  /** Transmission medium (`t` key): `d` direct, `f` file, `t` temp file, `s` shared memory. */
  medium: string;
  payload: string;
}

export type KittyCommand =
  | {
      kind: "transmit";
      image: KittyTransmission;
      /** `a=T` displays the image immediately; `a=t` only stores it. */
      display: boolean;
      placement: KittyPlacementSpec;
      quiet: number;
    }
  | {
      kind: "place";
      imageId?: number;
      imageNumber?: number;
      placement: KittyPlacementSpec;
      quiet: number;
    }
  | {
      kind: "delete";
      target: string;
      imageId?: number;
      imageNumber?: number;
      placementId?: number;
      quiet: number;
    }
  | { kind: "query"; id?: number; quiet: number }
  | { kind: "unsupported"; action: string; id?: number; quiet: number };

/** Ordered pieces of one output chunk: text for xterm, or an image command. */
export type KittySegment = string | KittyCommand;

type Control = Record<string, string>;

function intValue(control: Control, key: string): number | undefined {
  const raw = control[key];
  if (raw === undefined || raw === "") return undefined;
  const value = Number(raw);
  return Number.isFinite(value) ? Math.trunc(value) : undefined;
}

function placementSpec(control: Control): KittyPlacementSpec {
  return {
    placementId: intValue(control, "p"),
    columns: intValue(control, "c"),
    rows: intValue(control, "r"),
    pixelX: intValue(control, "x") ?? 0,
    pixelY: intValue(control, "y") ?? 0,
    cellX: intValue(control, "X") ?? 0,
    cellY: intValue(control, "Y") ?? 0,
    z: intValue(control, "z") ?? 0,
    noCursorMove: intValue(control, "C") === 1,
  };
}

/** Find the `ESC \` (or BEL) terminating a kitty APC sequence. */
function findTerminator(data: string, from: number): { index: number; next: number } | undefined {
  for (let i = from; i < data.length; i++) {
    if (data[i] === "\x07") return { index: i, next: i + 1 };
    if (data[i] === "\x1b" && data[i + 1] === "\\") return { index: i, next: i + 2 };
  }
  return undefined;
}

/** Index of a trailing partial `ESC _ G` introducer, if the chunk ends in one. */
function partialIntroducer(data: string, from: number): number {
  for (let i = data.length - 1; i >= from && i >= data.length - 3; i--) {
    if (data[i] !== "\x1b") continue;
    const tail = data.slice(i);
    if (tail === "\x1b" || tail === "\x1b_" || tail === "\x1b_G") return i;
  }
  return -1;
}

/**
 * Incremental parser for kitty's APC graphics sequences.
 *
 * Chunks may split an escape sequence (or a base64 payload) anywhere, so
 * incomplete input is kept in `pending` until the terminator arrives. Chunked
 * transmissions (`m=1`) are accumulated until the final chunk before a command
 * is emitted, which keeps base64 decoding in one place.
 */
export class KittyStreamParser {
  private pending = "";
  private chunk: { control: Control; payload: string } | undefined;

  reset(): void {
    this.pending = "";
    this.chunk = undefined;
  }

  push(data: string): KittySegment[] {
    const buffer = this.pending + data;
    this.pending = "";
    const out: KittySegment[] = [];
    let cursor = 0;

    for (;;) {
      const start = buffer.indexOf("\x1b_G", cursor);
      if (start < 0) {
        const partial = partialIntroducer(buffer, cursor);
        if (partial >= 0) {
          if (partial > cursor) out.push(buffer.slice(cursor, partial));
          this.pending = buffer.slice(partial);
          return out;
        }
        if (cursor < buffer.length) out.push(buffer.slice(cursor));
        return out;
      }
      if (start > cursor) out.push(buffer.slice(cursor, start));

      const end = findTerminator(buffer, start + 3);
      if (!end) {
        this.pending = buffer.slice(start);
        // A malformed stream without a terminator must not grow forever.
        if (this.pending.length > MAX_PENDING) this.pending = "";
        return out;
      }

      const body = buffer.slice(start + 3, end.index);
      out.push(...this.parseBody(body));
      cursor = end.next;
    }
  }

  private parseBody(body: string): KittySegment[] {
    const separator = body.indexOf(";");
    const controlText = separator >= 0 ? body.slice(0, separator) : body;
    let payload = separator >= 0 ? body.slice(separator + 1) : "";
    const control: Control = {};
    for (const part of controlText.split(",")) {
      if (!part) continue;
      const equals = part.indexOf("=");
      if (equals < 0) continue;
      control[part.slice(0, equals)] = part.slice(equals + 1);
    }

    // Chunked transmission: hold the payload until the last `m=0` chunk.
    const more = intValue(control, "m") === 1;
    if (this.chunk) {
      this.chunk.payload += payload;
      for (const [key, value] of Object.entries(control)) {
        if (key !== "m") this.chunk.control[key] = value;
      }
      if (more) return [];
      payload = this.chunk.payload;
      for (const [key, value] of Object.entries(this.chunk.control)) {
        if (control[key] === undefined) control[key] = value;
      }
      this.chunk = undefined;
    } else if (more) {
      this.chunk = { control: { ...control }, payload };
      return [];
    }

    const action = control.a || "t";
    const quiet = intValue(control, "q") ?? 0;
    const id = intValue(control, "i");
    const number = intValue(control, "I");

    switch (action) {
      case "t":
      case "T":
        return [
          {
            kind: "transmit",
            image: {
              id,
              number,
              format: intValue(control, "f") ?? 32,
              width: intValue(control, "s"),
              height: intValue(control, "v"),
              medium: control.t || "d",
              payload,
            },
            display: action === "T",
            placement: placementSpec(control),
            quiet,
          },
        ];
      case "p":
        return [
          {
            kind: "place",
            imageId: id,
            imageNumber: number,
            placement: placementSpec(control),
            quiet,
          },
        ];
      case "d":
        return [
          {
            kind: "delete",
            target: control.d || "a",
            imageId: id,
            imageNumber: number,
            placementId: intValue(control, "p"),
            quiet,
          },
        ];
      case "q":
        return [{ kind: "query", id, quiet }];
      default:
        return [{ kind: "unsupported", action, id, quiet }];
    }
  }
}

interface StoredImage {
  id: number;
  width: number;
  height: number;
  source: HTMLCanvasElement | HTMLImageElement | undefined;
}

interface StoredPlacement {
  image: StoredImage;
  marker: { line: number; isDisposed?: boolean; dispose: () => void } | undefined;
  line: number;
  col: number;
  spec: KittyPlacementSpec;
  columns: number;
  rows: number;
  element?: HTMLDivElement;
  content?: HTMLCanvasElement | HTMLImageElement;
}

/** Build an RGBA canvas from base64-encoded 24/32-bit pixels. */
function rawPixelsToCanvas(
  payload: string,
  width: number,
  height: number,
  format: number,
): HTMLCanvasElement | undefined {
  if (typeof document === "undefined") return undefined;
  const channels = format === 24 ? 3 : 4;
  const binary = decodeBase64(payload);
  if (!binary || binary.length !== width * height * channels) return undefined;

  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) return undefined;
  const pixels = ctx.createImageData(width, height);
  if (channels === 4) {
    pixels.data.set(binary);
  } else {
    for (let src = 0, dst = 0; src < binary.length; src += 3, dst += 4) {
      pixels.data[dst] = binary[src];
      pixels.data[dst + 1] = binary[src + 1];
      pixels.data[dst + 2] = binary[src + 2];
      pixels.data[dst + 3] = 255;
    }
  }
  ctx.putImageData(pixels, 0, 0);
  return canvas;
}

function decodeBase64(payload: string): Uint8Array | undefined {
  const clean = payload.replace(/\s+/g, "");
  if (!clean || clean.length % 4 !== 0 || !/^[A-Za-z0-9+/]+={0,2}$/.test(clean)) return undefined;
  try {
    const binary = atob(clean);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes;
  } catch {
    return undefined;
  }
}

/**
 * Per-terminal kitty graphics state: parsed commands, stored images, image
 * placements and the overlay layer that paints them.
 */
export class KittyGraphics {
  private parser = new KittyStreamParser();
  private images = new Map<number, StoredImage>();
  private placements: StoredPlacement[] = [];
  private nextImageId = 1;
  private layer: HTMLDivElement | undefined;
  private renderScheduled = false;
  private disposables: Array<{ dispose: () => void }> = [];
  private responder: ((data: string) => void) | undefined;

  constructor(private readonly terminal: Terminal) {
    this.hookViewport();
  }

  /** Route protocol replies (e.g. `i=1;OK`) back to the program in the PTY. */
  setResponder(responder: (data: string) => void): void {
    this.responder = responder;
  }

  /** Parse an output chunk into text/command segments. */
  feed(data: string): KittySegment[] {
    return this.parser.push(data);
  }

  /** Execute one command. Returns how many rows the terminal cursor should advance. */
  handle(command: KittyCommand): number {
    switch (command.kind) {
      case "transmit":
        return this.handleTransmit(command);
      case "place":
        return this.handlePlace(command);
      case "delete":
        this.handleDelete(command);
        this.reply(command.imageId, command.quiet, "OK");
        return 0;
      case "query":
        this.reply(command.id, command.quiet, "OK");
        return 0;
      case "unsupported":
        this.reply(command.id, command.quiet, `ENOTSUP:${command.action}`);
        return 0;
    }
  }

  dispose(): void {
    for (const disposable of this.disposables) disposable.dispose();
    this.disposables = [];
    for (const placement of this.placements) {
      placement.element?.remove();
      placement.marker?.dispose();
    }
    this.placements = [];
    this.images.clear();
    this.layer?.remove();
    this.layer = undefined;
  }

  private handleTransmit(command: Extract<KittyCommand, { kind: "transmit" }>): number {
    const { image } = command;
    if (image.medium !== "d") {
      this.reply(image.id, command.quiet, "ENOTSUP:transmission-medium");
      return 0;
    }
    if (image.payload.length > MAX_PAYLOAD_LENGTH) {
      this.reply(image.id, command.quiet, "E2BIG:payload");
      return 0;
    }

    const id = image.id ?? image.number ?? this.nextImageId;
    this.nextImageId = Math.max(this.nextImageId, id + 1);

    let stored: StoredImage;
    if (image.format === 100) {
      if (!image.payload) {
        this.reply(id, command.quiet, "EINVAL:empty-payload");
        return 0;
      }
      stored = { id, width: image.width ?? 0, height: image.height ?? 0, source: undefined };
      if (typeof document !== "undefined") {
        const element = document.createElement("img");
        element.alt = "";
        element.onload = () => {
          if (element.naturalWidth > 0 && element.naturalHeight > 0) {
            stored.width = element.naturalWidth;
            stored.height = element.naturalHeight;
          }
          this.updatePlacementSizes(stored);
          this.scheduleRender();
        };
        element.src = `data:image/png;base64,${image.payload}`;
        stored.source = element;
      }
    } else if (image.format === 24 || image.format === 32) {
      const width = image.width ?? 0;
      const height = image.height ?? 0;
      if (width <= 0 || height <= 0) {
        this.reply(id, command.quiet, "EINVAL:missing-dimensions");
        return 0;
      }
      if (width * height > MAX_IMAGE_PIXELS) {
        this.reply(id, command.quiet, "E2BIG:image");
        return 0;
      }
      const source = rawPixelsToCanvas(image.payload, width, height, image.format);
      if (!source) {
        this.reply(id, command.quiet, "EINVAL:bad-payload");
        return 0;
      }
      stored = { id, width, height, source };
    } else {
      this.reply(id, command.quiet, "EINVAL:format");
      return 0;
    }

    this.storeImage(stored);
    this.reply(id, command.quiet, "OK");

    if (!command.display) return 0;
    return this.addPlacement(stored, command.placement);
  }

  private handlePlace(command: Extract<KittyCommand, { kind: "place" }>): number {
    const image =
      (command.imageId !== undefined ? this.images.get(command.imageId) : undefined) ??
      (command.imageNumber !== undefined
        ? Array.from(this.images.values()).find((candidate) => candidate.id === command.imageNumber)
        : undefined);
    if (!image) {
      this.reply(command.imageId, command.quiet, "ENOENT:image");
      return 0;
    }
    const rows = this.addPlacement(image, command.placement);
    this.reply(image.id, command.quiet, "OK");
    return rows;
  }

  private handleDelete(command: Extract<KittyCommand, { kind: "delete" }>): void {
    const removeImage = (id: number) => {
      this.images.delete(id);
      this.placements = this.placements.filter((placement) => {
        if (placement.image.id !== id) return true;
        placement.element?.remove();
        placement.marker?.dispose();
        return false;
      });
    };

    switch (command.target) {
      case "a":
        for (const id of Array.from(this.images.keys())) removeImage(id);
        break;
      case "i":
      case "I": {
        const id = command.imageId ?? command.imageNumber;
        if (id !== undefined) removeImage(id);
        break;
      }
      case "p": {
        if (command.placementId === undefined) break;
        this.placements = this.placements.filter((placement) => {
          if (placement.spec.placementId !== command.placementId) return true;
          placement.element?.remove();
          placement.marker?.dispose();
          return false;
        });
        break;
      }
      default:
        // x / y / z / … deletes only affect regions we do not track.
        break;
    }
    this.scheduleRender();
  }

  private storeImage(image: StoredImage): void {
    this.images.set(image.id, image);
    while (this.images.size > MAX_IMAGES) {
      const oldest = this.images.keys().next().value;
      if (oldest === undefined) break;
      this.images.delete(oldest);
      this.placements = this.placements.filter((placement) => {
        if (placement.image.id !== oldest) return true;
        placement.element?.remove();
        placement.marker?.dispose();
        return false;
      });
    }
  }

  private addPlacement(image: StoredImage, spec: KittyPlacementSpec): number {
    const buffer = this.terminal.buffer?.active as
      | { cursorX?: number; cursorY?: number; baseY?: number }
      | undefined;
    const col = (buffer?.cursorX ?? 0) + spec.cellX;
    const lineOffset = spec.cellY;
    const marker = this.registerMarker(lineOffset);
    const line = marker?.line ?? (buffer?.baseY ?? 0) + (buffer?.cursorY ?? 0) + lineOffset;
    const placement: StoredPlacement = {
      image,
      marker,
      line,
      col,
      spec,
      columns: 1,
      rows: 1,
    };
    this.sizePlacement(placement);
    this.placements.push(placement);
    this.scheduleRender();
    return spec.noCursorMove ? 0 : placement.rows;
  }

  private registerMarker(offset: number): StoredPlacement["marker"] {
    const terminal = this.terminal as Terminal & {
      registerMarker?: (offset?: number) => {
        line: number;
        isDisposed?: boolean;
        dispose: () => void;
      };
    };
    try {
      return terminal.registerMarker?.(offset);
    } catch {
      return undefined;
    }
  }

  private updatePlacementSizes(image: StoredImage): void {
    for (const placement of this.placements) {
      if (placement.image !== image) continue;
      this.sizePlacement(placement);
    }
  }

  private sizePlacement(placement: StoredPlacement): void {
    const { width, height } = placement.image;
    const cell = this.cellSize();
    const { columns, rows } = placement.spec;
    let cols = columns;
    let lineCount = rows;
    if (cols === undefined && lineCount === undefined) {
      cols = width > 0 ? Math.max(1, Math.ceil(width / cell.width)) : 1;
      lineCount = height > 0 ? Math.max(1, Math.ceil(height / cell.height)) : 1;
    } else if (lineCount === undefined) {
      lineCount =
        cols !== undefined && width > 0 && height > 0
          ? Math.max(1, Math.ceil(((height / width) * cols * cell.width) / cell.height))
          : 1;
    } else if (cols === undefined) {
      cols =
        width > 0 && height > 0
          ? Math.max(1, Math.ceil((width / height) * lineCount * (cell.height / cell.width)))
          : 1;
    }
    placement.columns = cols ?? 1;
    placement.rows = lineCount ?? 1;
  }

  private cellSize(): { width: number; height: number } {
    const element = this.terminal.element;
    const screen = element?.querySelector(".xterm-screen") as HTMLElement | null;
    const rect = screen?.getBoundingClientRect();
    if (
      rect &&
      rect.width > 0 &&
      rect.height > 0 &&
      this.terminal.cols > 0 &&
      this.terminal.rows > 0
    ) {
      return { width: rect.width / this.terminal.cols, height: rect.height / this.terminal.rows };
    }
    return { ...FALLBACK_CELL };
  }

  private hookViewport(): void {
    const terminal = this.terminal as Terminal & {
      onScroll?: (handler: () => void) => { dispose: () => void };
      onResize?: (handler: () => void) => { dispose: () => void };
    };
    try {
      const scroll = terminal.onScroll?.(() => this.scheduleRender());
      if (scroll) this.disposables.push(scroll);
      const resize = terminal.onResize?.(() => {
        for (const placement of this.placements) this.sizePlacement(placement);
        this.scheduleRender();
      });
      if (resize) this.disposables.push(resize);
    } catch {
      // Stubbed terminal (tests) without these events.
    }
  }

  private ensureLayer(): boolean {
    if (this.layer) return true;
    if (typeof document === "undefined") return false;
    const element = this.terminal.element;
    if (!element) return false;
    const layer = document.createElement("div");
    layer.className = "kitty-image-layer";
    element.appendChild(layer);
    this.layer = layer;
    return true;
  }

  private scheduleRender(): void {
    if (this.renderScheduled) return;
    this.renderScheduled = true;
    const run = () => {
      this.renderScheduled = false;
      this.render();
    };
    if (typeof requestAnimationFrame === "function") requestAnimationFrame(run);
    else setTimeout(run, 16);
  }

  private render(): void {
    if (!this.ensureLayer() || !this.layer) return;
    const element = this.terminal.element;
    if (!element) return;
    const screen = element.querySelector(".xterm-screen") as HTMLElement | null;
    const screenRect = screen?.getBoundingClientRect();
    const rootRect = element.getBoundingClientRect();
    const originX = screenRect ? screenRect.left - rootRect.left : 0;
    const originY = screenRect ? screenRect.top - rootRect.top : 0;
    const cell = this.cellSize();
    const viewportY = this.terminal.buffer?.active?.viewportY ?? 0;

    for (const placement of this.placements) {
      if (placement.marker?.isDisposed) continue;
      const line = placement.marker?.line ?? placement.line;
      const y = originY + (line - viewportY) * cell.height + placement.spec.pixelY;
      const x = originX + placement.col * cell.width + placement.spec.pixelX;
      const width = placement.columns * cell.width;
      const height = placement.rows * cell.height;

      const node = this.placementElement(placement);
      if (!node) continue;
      node.style.transform = `translate3d(${Math.round(x)}px, ${Math.round(y)}px, 0)`;
      node.style.width = `${Math.round(width)}px`;
      node.style.height = `${Math.round(height)}px`;
      node.style.zIndex = String(placement.spec.z);
      const visible = y + height > 0 && y < element.clientHeight && width > 0 && height > 0;
      node.style.display = visible ? "block" : "none";
    }
  }

  private placementElement(placement: StoredPlacement): HTMLDivElement | undefined {
    if (placement.element) return placement.element;
    if (!this.layer || typeof document === "undefined") return undefined;
    const wrapper = document.createElement("div");
    wrapper.className = "kitty-image";
    const source = placement.image.source;
    if (source) {
      if (source instanceof HTMLImageElement) {
        const image = document.createElement("img");
        image.src = source.src;
        image.alt = "";
        wrapper.appendChild(image);
        placement.content = image;
      } else {
        source.style.width = "100%";
        source.style.height = "100%";
        source.style.display = "block";
        wrapper.appendChild(source);
        placement.content = source;
      }
    }
    this.layer.appendChild(wrapper);
    placement.element = wrapper;
    return wrapper;
  }

  private reply(id: number | undefined, quiet: number, message: string): void {
    if (!this.responder || quiet >= 2) return;
    if (message === "OK" && quiet >= 1) return;
    const prefix = id === undefined ? "" : `i=${id};`;
    this.responder(`\x1b_G${prefix}${message}\x1b\\`);
  }
}
