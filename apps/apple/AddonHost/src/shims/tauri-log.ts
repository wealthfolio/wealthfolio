// Host diagnostics stay in the web view's console; nothing is sent to the app.
export const error = async (message: string) => console.error(message);
export const warn = async (message: string) => console.warn(message);
export const info = async (message: string) => console.info(message);
export const debug = async (message: string) => console.debug(message);
export const trace = async (message: string) => console.debug(message);
