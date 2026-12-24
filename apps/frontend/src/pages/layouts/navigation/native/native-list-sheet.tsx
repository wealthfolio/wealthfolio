import {
  dismissNativeSheet,
  presentNativeSheet,
  updateNativeSheet,
  type NativeSheetContent,
} from "@/adapters";
import { useDirection } from "@wealthfolio/ui";
import { useEffect, useEffectEvent, useId, useRef, useState, type ReactNode } from "react";
import { drawAvatar, drawIcon, toHexColor } from "./draw-icon";

export interface NativeListSheetRow {
  id: string;
  title: string;
  subtitle?: string;
  icon?: ReactNode;
  /** Shared by rows with the same icon, for it to be drawn once; the row's id if absent. */
  iconKey?: string;
  /** The icon is a profile avatar, which keeps its colours. */
  isAvatar?: boolean;
  /** A dot on the icon, in the theme's colour for it. */
  badge?: "warning" | "error";
  /** The current destination. */
  isActive?: boolean;
  isDisabled?: boolean;
  /** Replaces the title and subtitle for VoiceOver. */
  accessibilityLabel?: string;
  onSelect?: () => void;
}

export interface NativeListSheetSection {
  title?: string;
  rows: NativeListSheetRow[];
}

interface NativeListSheetProps {
  title: string;
  closeLabel: string;
  /** Sections without rows are left out. */
  sections: NativeListSheetSection[];
  /** Adds a search field. The rows are filtered by whoever renders this. */
  search?: { placeholder: string; emptyText: string; onChange: (text: string) => void };
  /** A chevron at the end of each row, for rows that open a page. */
  showsChevrons?: boolean;
  /** The sheet is gone, however it was closed. */
  onClose: () => void;
  /** The sheet doesn't work: show a web one instead. */
  onUnavailable: () => void;
}

const warn = (error: unknown) => console.warn("Native sheet:", error);

/**
 * One of the iOS app's system sheets with a list, presented while this is mounted. It
 * renders only the rows' icons and the theme's colours, hidden, for the native sheet to
 * be given them.
 */
export function NativeListSheet({
  title,
  closeLabel,
  sections,
  search,
  showsChevrons = false,
  onClose,
  onUnavailable,
}: NativeListSheetProps) {
  const sheetId = useId();
  const iconsRef = useRef<HTMLDivElement>(null);
  const colorsRef = useRef<HTMLDivElement>(null);
  const rtl = useDirection() === "rtl";
  // What the open sheet shows, or null before it opens.
  const [shownKey, setShownKey] = useState<string | null>(null);
  const isUpdatingRef = useRef(false);
  // Every row it was sent: the user can tap one that a new search has just ruled out.
  const sentRowsRef = useRef(new Map<string, NativeListSheetRow>());
  // The sheet outlives this component while it slides away: nothing it says then is for it.
  const isMountedRef = useRef(false);

  const rows = sections.flatMap((section) => section.rows);
  const icons = new Map(
    rows.filter((row) => row.icon).map((row) => [row.iconKey ?? row.id, row] as const),
  );
  const content: Omit<NativeSheetContent, "icons"> = {
    sections: sections
      .filter((section) => section.rows.length > 0)
      .map((section) => ({
        title: section.title,
        rows: section.rows.map((row) => ({
          id: row.id,
          title: row.title,
          subtitle: row.subtitle,
          iconKey: row.icon ? (row.iconKey ?? row.id) : undefined,
          isAvatar: row.isAvatar ?? false,
          badge: row.badge,
          isActive: row.isActive ?? false,
          isDisabled: row.isDisabled ?? false,
          accessibilityLabel: row.accessibilityLabel,
        })),
      })),
  };
  // The rows are new objects on every render; only what the sheet shows matters.
  const contentKey = JSON.stringify(content);

  const drawContent = useEffectEvent(async (): Promise<NativeSheetContent> => {
    for (const row of rows) sentRowsRef.current.set(row.id, row);
    const drawn: Record<string, string> = {};
    await Promise.all(
      Array.from(iconsRef.current?.children ?? [], async (element) => {
        const key = (element as HTMLElement).dataset.iconKey!;
        const draw = icons.get(key)?.isAvatar ? drawAvatar : drawIcon;
        // Without its icon a row gets a placeholder.
        await draw(element).then((icon) => (drawn[key] = icon), warn);
      }),
    );
    return { ...content, icons: drawn };
  });

  /** Whether it got as far as presenting the sheet. */
  const present = useEffectEvent(async (isCancelled: () => boolean): Promise<boolean> => {
    const key = contentKey;
    const drawnContent = await drawContent();
    if (isCancelled()) return false;
    await presentNativeSheet(
      {
        sheetId,
        title,
        closeLabel,
        content: drawnContent,
        search: search && { placeholder: search.placeholder, emptyText: search.emptyText },
        showsChevrons,
        rtl,
        dark: document.documentElement.classList.contains("dark"),
        textScale: parseFloat(getComputedStyle(document.documentElement).fontSize) / 16,
        // The web fonts have no Arabic, which shows in one sans font whatever the setting.
        fontStyle: rtl ? "sans" : readFontStyle(),
        colors: readColors(colorsRef.current!),
      },
      {
        onRowSelected: (id) => handleRowSelected(id),
        onSearchChanged: (text) => handleSearchChanged(text),
        onDismissed: () => handleDismissed(),
      },
    );
    if (!isCancelled()) setShownKey(key);
    return true;
  });
  const handleRowSelected = useEffectEvent((id: string) => {
    if (!isMountedRef.current) return;
    const row = rows.find((candidate) => candidate.id === id) ?? sentRowsRef.current.get(id);
    row?.onSelect?.();
  });
  const handleSearchChanged = useEffectEvent((text: string) => {
    if (isMountedRef.current) search?.onChange(text);
  });
  const handleDismissed = useEffectEvent(() => {
    if (isMountedRef.current) onClose();
  });
  const giveUp = useEffectEvent((error: unknown) => {
    warn(error);
    if (isMountedRef.current) onUnavailable();
  });

  useEffect(() => {
    let cancelled = false;
    isMountedRef.current = true;
    const presentation = present(() => cancelled).catch((error: unknown) => {
      giveUp(error);
      return false;
    });
    // After it: one that is still on its way would miss its dismissal, and stay.
    const dismiss = async () => {
      if (await presentation) await dismissNativeSheet(sheetId);
    };
    return () => {
      cancelled = true;
      isMountedRef.current = false;
      dismiss().catch(warn);
    };
  }, [sheetId]);

  // One update at a time: if the rows change meanwhile, even back to what they were, the
  // new `shownKey` runs this again.
  useEffect(() => {
    if (shownKey === null || shownKey === contentKey || isUpdatingRef.current) return;
    isUpdatingRef.current = true;
    const update = async () => {
      await updateNativeSheet(sheetId, await drawContent());
      isUpdatingRef.current = false;
      setShownKey(contentKey);
    };
    update().catch((error: unknown) => giveUp(error));
  }, [sheetId, shownKey, contentKey]);

  return (
    <div aria-hidden="true" className="hidden">
      <div ref={iconsRef}>
        {Array.from(icons, ([key, row]) => (
          <span key={key} data-icon-key={key}>
            {row.icon}
          </span>
        ))}
      </div>
      <div ref={colorsRef}>
        <span className="text-foreground" />
        <span className="text-muted-foreground" />
        <span className="text-background" />
        <span className="text-primary" />
        <span className="text-border/70" />
        <span className="text-warning" />
        <span className="text-destructive" />
      </div>
    </div>
  );
}

/** The app's font setting, which `settings-provider.tsx` keeps as a class on the body. */
function readFontStyle() {
  const { classList } = document.body;
  if (classList.contains("font-serif")) return "serif";
  return classList.contains("font-mono") ? "mono" : "sans";
}

/** The theme's colours, from the swatches above. */
function readColors(swatches: HTMLElement) {
  const [text, mutedText, background, activeText, separator, warning, error] = Array.from(
    swatches.children,
    (swatch) => toHexColor(getComputedStyle(swatch).color),
  );
  return { text, mutedText, background, activeText, separator, warning, error };
}
