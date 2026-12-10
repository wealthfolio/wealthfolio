// Toasts from the host code are shown by the app, natively.
import { notifyNative } from "./native-channel";

interface ToastOptions {
  description?: unknown;
  duration?: number;
}

function show(style: string, title: unknown, options?: ToastOptions) {
  notifyNative("toast", {
    style,
    title: String(title ?? ""),
    description: options?.description == null ? undefined : String(options.description),
  });
  return 0;
}

type ToastFn = ((title: unknown, options?: ToastOptions) => number) & {
  success: (title: unknown, options?: ToastOptions) => number;
  error: (title: unknown, options?: ToastOptions) => number;
  warning: (title: unknown, options?: ToastOptions) => number;
  info: (title: unknown, options?: ToastOptions) => number;
  message: (title: unknown, options?: ToastOptions) => number;
  loading: (title: unknown, options?: ToastOptions) => number;
  dismiss: (id?: unknown) => void;
};

export const toast: ToastFn = Object.assign(
  (title: unknown, options?: ToastOptions) => show("default", title, options),
  {
    success: (title: unknown, options?: ToastOptions) => show("success", title, options),
    error: (title: unknown, options?: ToastOptions) => show("error", title, options),
    warning: (title: unknown, options?: ToastOptions) => show("warning", title, options),
    info: (title: unknown, options?: ToastOptions) => show("info", title, options),
    message: (title: unknown, options?: ToastOptions) => show("default", title, options),
    loading: (title: unknown, options?: ToastOptions) => show("info", title, options),
    dismiss: () => {},
  },
);
