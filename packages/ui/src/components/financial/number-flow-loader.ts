import * as React from "react";

type NumberFlowComponent = typeof import("@number-flow/react").default;

let cachedNumberFlow: NumberFlowComponent | null = null;
let numberFlowPromise: Promise<NumberFlowComponent> | null = null;

function loadNumberFlow(): Promise<NumberFlowComponent> {
  if (!numberFlowPromise) {
    numberFlowPromise = import("@number-flow/react")
      .then((module) => {
        cachedNumberFlow = module.default;
        return cachedNumberFlow;
      })
      .catch((error) => {
        numberFlowPromise = null;
        throw error;
      });
  }
  return numberFlowPromise;
}

// Dynamic import avoids SSR issues; caching at module scope keeps rows mounted
// after the first load from re-importing and re-rendering on mount.
export function useNumberFlow(): NumberFlowComponent | null {
  const [Component, setComponent] = React.useState<NumberFlowComponent | null>(
    () => cachedNumberFlow,
  );

  React.useEffect(() => {
    if (Component) return;
    let active = true;
    void loadNumberFlow()
      .then((loaded) => {
        if (active) setComponent(() => loaded);
      })
      .catch(() => {
        // Fall back to static formatted text when the dynamic chunk fails to load.
      });
    return () => {
      active = false;
    };
  }, [Component]);

  return Component;
}
