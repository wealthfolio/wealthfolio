import { selectNativeTab, setNativeTabBar, setNativeTabBarHidden } from "@/adapters";
import { useDirection } from "@wealthfolio/ui";
import { useEffect, useEffectEvent, useRef, useState, type ReactNode, type RefObject } from "react";
import { drawIcon, toHexColor } from "./draw-icon";
import { useIsPopupOpen } from "./use-is-popup-open";

export interface NativeTabBarItem {
  id: string;
  title: string;
  icon: ReactNode;
  /** Opens something over the page instead of being a destination. */
  isAction?: boolean;
}

interface NativeTabBarProps {
  items: NativeTabBarItem[];
  /** The current route's item, or null when none is. */
  selectedId: string | null;
  onSelect: (id: string) => void;
  /** The bar's height in CSS pixels, or null once it is gone. */
  onHeightChange?: (height: number | null) => void;
  /** The bar doesn't work: show a web one instead. */
  onUnavailable: () => void;
  /** A web bar, shown while the native one is hidden for a popup. */
  children: ReactNode;
}

const warn = (error: unknown) => console.warn("Native tab bar:", error);

/**
 * The iOS app's UIKit tab bar, shown while this is mounted. The icons are rendered
 * hidden, for the native bar to be given the same ones as the web bar.
 *
 * While a popup is open the native bar is hidden, and `children` are under the popup as
 * the web bar would be. So if a popup is wrongly taken for open, there is still a bar.
 */
export function NativeTabBar({
  items,
  selectedId,
  onSelect,
  onHeightChange,
  onUnavailable,
  children,
}: NativeTabBarProps) {
  const iconsRef = useRef<HTMLDivElement>(null);
  const rtl = useDirection() === "rtl";
  const { dark, tint } = useAppearance(iconsRef);
  const isPopupOpen = useIsPopupOpen();
  const [isHidden, setIsHidden] = useState(false);

  // The native bar outlives this component, hidden: nothing it says after is for it.
  const isMountedRef = useRef(false);
  const handleSelect = useEffectEvent((id: string) => {
    if (isMountedRef.current) onSelect(id);
  });
  const changeHeight = useEffectEvent((next: number | null) => {
    if (isMountedRef.current) onHeightChange?.(next);
  });
  const giveUp = useEffectEvent((error: unknown) => {
    warn(error);
    if (isMountedRef.current) onUnavailable();
  });

  useEffect(() => {
    isMountedRef.current = true;
    return () => {
      void setNativeTabBarHidden(true).catch(warn);
      changeHeight(null);
      isMountedRef.current = false;
    };
  }, []);

  const readSelectedId = useEffectEvent(() => selectedId);
  // The items are new objects on every render, but rarely change.
  const tabsKey = JSON.stringify(
    items.map(({ id, title, isAction = false }) => ({ id, title, isAction })),
  );
  useEffect(() => {
    // The appearance is read once mounted.
    if (!tint) return;
    let cancelled = false;
    const show = async () => {
      const tabs = JSON.parse(tabsKey) as { id: string; title: string; isAction: boolean }[];
      const icons = Array.from(iconsRef.current?.children ?? []);
      const drawn = await Promise.all(
        icons.map((icon) =>
          drawIcon(icon).catch((error: unknown) => {
            warn(error);
            return null;
          }),
        ),
      );
      if (cancelled) return;
      const shownId = readSelectedId();
      const bar = await setNativeTabBar(
        {
          tabs: tabs.map((tab, index) => ({ ...tab, icon: drawn[index] })),
          selectedId: shownId,
          rtl,
          dark,
          tint,
        },
        {
          onSelected: (id) => handleSelect(id),
          onHeightChanged: (next) => changeHeight(next),
        },
      );
      if (cancelled) return;
      changeHeight(bar.height);
      // The route may have changed before the bar was there to follow it.
      if (readSelectedId() !== shownId) await selectNativeTab(readSelectedId());
    };
    show().catch((error: unknown) => {
      if (!cancelled) giveUp(error);
    });
    return () => {
      cancelled = true;
    };
  }, [tabsKey, rtl, dark, tint]);

  useEffect(() => {
    selectNativeTab(selectedId).catch((error: unknown) => giveUp(error));
  }, [selectedId]);

  useEffect(() => {
    let cancelled = false;
    setNativeTabBarHidden(isPopupOpen).then(
      () => {
        if (!cancelled) setIsHidden(isPopupOpen);
      },
      (error: unknown) => giveUp(error),
    );
    return () => {
      cancelled = true;
    };
  }, [isPopupOpen]);

  return (
    <>
      <div ref={iconsRef} aria-hidden="true" className="text-foreground hidden">
        {items.map((item) => (
          <span key={item.id}>{item.icon}</span>
        ))}
      </div>
      {/* Until the native bar is back, for there always to be one. */}
      {(isPopupOpen || isHidden) && children}
    </>
  );
}

/** Whether the theme is dark, and the text colour of `ref`, kept current as it changes. */
function useAppearance(ref: RefObject<HTMLElement | null>) {
  const [appearance, setAppearance] = useState({ dark: false, tint: "" });

  useEffect(() => {
    const root = document.documentElement;
    const read = () => {
      if (!ref.current) return;
      const dark = root.classList.contains("dark");
      const tint = toHexColor(getComputedStyle(ref.current).color);
      setAppearance((current) =>
        current.dark === dark && current.tint === tint ? current : { dark, tint },
      );
    };
    read();
    // The theme and its palette are attributes of <html>.
    const observer = new MutationObserver(read);
    observer.observe(root, { attributes: true });
    return () => observer.disconnect();
  }, [ref]);

  return appearance;
}
