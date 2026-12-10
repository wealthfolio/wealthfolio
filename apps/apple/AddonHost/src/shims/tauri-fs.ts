export const BaseDirectory = {} as Record<string, number>;
export type FileHandle = never;
export async function open(): Promise<never> {
  throw new Error("not_implemented");
}
export async function startAccessingSecurityScopedResource() {}
export async function stopAccessingSecurityScopedResource() {}
