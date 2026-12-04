/**
 * 会话级归档密码缓存：仅存内存，应用退出即清除。
 * 取代原先写入 localStorage 的明文持久化（webview 存储未加密，落盘有泄露风险）。
 */
const passwords = new Map<string, string>();

export function getSessionPassword(archivePath: string): string | null {
  return passwords.get(archivePath) ?? null;
}

export function setSessionPassword(archivePath: string, password: string): void {
  passwords.set(archivePath, password);
}

export function removeSessionPassword(archivePath: string): void {
  passwords.delete(archivePath);
}
