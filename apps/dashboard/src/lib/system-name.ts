const BARE_MACOS_VERSION = /^\d{2}(\.\d+){1,2}$/;

export const systemName = (os: string) => (BARE_MACOS_VERSION.test(os) ? `macOS ${os}` : os || "–");
