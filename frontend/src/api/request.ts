interface Bridge {
  version: number
  request: (input: { method: string, path: string, contentType?: string, body?: string }) => Promise<{ status: number, contentType: string, body: ArrayBuffer }>
}
declare global { interface Window { codexProxyPlugin?: Bridge } }
export default async function request<T>(path: string, data?: unknown): Promise<T> {
  const host = window.codexProxyPlugin
  if (host?.version !== 2)
    throw new Error('请在 CPR 的插件管理页中打开')
  const reply = await host.request(data === undefined ? { path, method: 'GET' } : { path, method: 'POST', contentType: 'application/json', body: JSON.stringify(data) })
  if (!reply.contentType.startsWith('application/json'))
    throw new Error('宿主返回了不支持的格式')
  const parsed = JSON.parse(new TextDecoder().decode(reply.body))
  if (reply.status < 200 || reply.status >= 300)
    throw new Error(parsed?.error?.message ?? '操作失败，请刷新后重试')
  return parsed as T
}
