/**
 * Appearance sections of the General tab: font, Unicode, theme, rendering,
 * mouse, and the live font preview.
 */

import {
  CONTRAST_RATIO_MAX,
  CONTRAST_RATIO_MIN,
  FONT_SIZE_MAX,
  FONT_SIZE_MIN,
  getSettings,
  LETTER_SPACING_MAX,
  LETTER_SPACING_MIN,
  LINE_HEIGHT_MAX,
  LINE_HEIGHT_MIN,
  OPACITY_MAX,
  OPACITY_MIN,
  updateSettings,
} from "../settings";
import { THEMES } from "../themes";
import { setPreviewEl } from "./context";
import { controlRow, el, fontSelect, numberField, section, selectField, toggleField } from "./dom";

const PREVIEW_TEXT = "AaBb 日本語 中文 🎉 → ①②③ NFO nf ";

export function buildFontSection(): HTMLElement {
  const s = getSettings();
  const fontSection = section("Font");
  fontSection.appendChild(
    controlRow(
      "Font family",
      fontSelect(s.fontFamily, (fontFamily) => updateSettings({ fontFamily })),
      "Any font installed on your system",
    ),
  );
  fontSection.appendChild(
    controlRow(
      "Font size",
      numberField(s.fontSize, FONT_SIZE_MIN, FONT_SIZE_MAX, 1, (fontSize) =>
        updateSettings({ fontSize }),
      ),
      "px",
    ),
  );
  fontSection.appendChild(
    controlRow(
      "Line height",
      numberField(s.lineHeight, LINE_HEIGHT_MIN, LINE_HEIGHT_MAX, 0.1, (lineHeight) =>
        updateSettings({ lineHeight }),
      ),
      "× cell height",
    ),
  );
  fontSection.appendChild(
    controlRow(
      "Letter spacing",
      numberField(s.letterSpacing, LETTER_SPACING_MIN, LETTER_SPACING_MAX, 0.5, (letterSpacing) =>
        updateSettings({ letterSpacing }),
      ),
      "px",
    ),
  );
  fontSection.appendChild(
    controlRow(
      "Font weight",
      selectField(
        s.fontWeight,
        [
          { value: "normal", label: "Normal" },
          { value: "bold", label: "Bold" },
        ],
        (fontWeight) => updateSettings({ fontWeight }),
      ),
    ),
  );
  fontSection.appendChild(
    controlRow(
      "Bold weight",
      selectField(
        s.fontWeightBold,
        [
          { value: "normal", label: "Normal" },
          { value: "bold", label: "Bold" },
        ],
        (fontWeightBold) => updateSettings({ fontWeightBold }),
      ),
    ),
  );
  fontSection.appendChild(
    controlRow(
      "Font ligatures",
      toggleField(s.fontLigatures, (fontLigatures) => updateSettings({ fontLigatures })),
      "Render programming ligatures (e.g. ->, =>, ==) when the font supports them",
    ),
  );
  return fontSection;
}

export function buildUnicodeSection(): HTMLElement {
  const s = getSettings();
  const unicodeSection = section("Unicode");
  unicodeSection.appendChild(
    controlRow(
      "Unicode version",
      selectField(
        s.unicodeVersion,
        [
          { value: "6", label: "Unicode 6 (compat)" },
          { value: "11", label: "Unicode 11 (full)" },
        ],
        (unicodeVersion) => updateSettings({ unicodeVersion }),
      ),
      "Unicode 11 renders modern emoji and CJK at the correct width",
    ),
  );
  return unicodeSection;
}

export function buildThemeSection(): HTMLElement {
  const s = getSettings();
  const themeSection = section("Theme");
  themeSection.appendChild(
    controlRow(
      "Color theme",
      selectField(
        s.theme,
        THEMES.map((t) => ({ value: t.id, label: t.name })),
        (theme) => updateSettings({ theme }),
      ),
      "Applies to the terminal palette and the whole window chrome",
    ),
  );
  themeSection.appendChild(
    controlRow(
      "Background opacity",
      numberField(s.backgroundOpacity, OPACITY_MIN, OPACITY_MAX, 0.05, (backgroundOpacity) =>
        updateSettings({ backgroundOpacity }),
      ),
      "Below 1 the terminal background becomes translucent with a blur",
    ),
  );
  return themeSection;
}

export function buildRenderingSection(): HTMLElement {
  const s = getSettings();
  const renderSection = section("Rendering");
  renderSection.appendChild(
    controlRow(
      "Cursor blink",
      toggleField(s.cursorBlink, (cursorBlink) => updateSettings({ cursorBlink })),
    ),
  );
  renderSection.appendChild(
    controlRow(
      "Special keys bar",
      toggleField(s.specialKeysBar, (specialKeysBar) => updateSettings({ specialKeysBar })),
      "Row of Esc, Tab, Ctrl+C, arrow and Home/End buttons above the status bar",
    ),
  );
  renderSection.appendChild(
    controlRow(
      "Minimum contrast ratio",
      numberField(
        s.minimumContrastRatio,
        CONTRAST_RATIO_MIN,
        CONTRAST_RATIO_MAX,
        0.5,
        (minimumContrastRatio) => updateSettings({ minimumContrastRatio }),
      ),
      "Boost foreground text contrast against the background (1 = off)",
    ),
  );
  return renderSection;
}

export function buildMouseSection(): HTMLElement {
  const s = getSettings();
  const mouseSection = section("Mouse");
  mouseSection.appendChild(
    controlRow(
      "Copy on select",
      toggleField(s.copyOnSelect, (copyOnSelect) => updateSettings({ copyOnSelect })),
      "Selecting text copies it to the clipboard automatically",
    ),
  );
  mouseSection.appendChild(
    controlRow(
      "Middle-click paste",
      toggleField(s.pasteWithMiddleClick, (pasteWithMiddleClick) =>
        updateSettings({ pasteWithMiddleClick }),
      ),
      "Middle mouse button pastes the clipboard into the terminal",
    ),
  );
  return mouseSection;
}

/** Accessibility toggles: motion, focus visibility, and transparency. */
export function buildAccessibilitySection(): HTMLElement {
  const s = getSettings();
  const accessibilitySection = section("Accessibility");
  accessibilitySection.appendChild(
    controlRow(
      "Reduce motion",
      toggleField(s.reduceMotion, (reduceMotion) => updateSettings({ reduceMotion })),
      "Disable non-essential animations and transitions (the OS preference is always honored)",
    ),
  );
  accessibilitySection.appendChild(
    controlRow(
      "Always show focus indicators",
      toggleField(s.alwaysShowFocus, (alwaysShowFocus) => updateSettings({ alwaysShowFocus })),
      "Draw a strong focus ring around the active control, even after a mouse click",
    ),
  );
  accessibilitySection.appendChild(
    controlRow(
      "Reduce transparency",
      toggleField(s.reduceTransparency, (reduceTransparency) =>
        updateSettings({ reduceTransparency }),
      ),
      "Keep terminal and modal backgrounds fully opaque regardless of the opacity setting",
    ),
  );
  return accessibilitySection;
}

/** Font preview line; the overlay keeps it in sync with font settings. */
export function buildPreviewSection(): HTMLElement {
  const previewSection = section("Preview");
  const preview = el("div", "settings-preview");
  preview.textContent = PREVIEW_TEXT;
  previewSection.appendChild(preview);
  setPreviewEl(preview);
  return previewSection;
}
