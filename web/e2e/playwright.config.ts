import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { defineConfig, devices } from '@playwright/test'

const __dirname = path.dirname(fileURLToPath(import.meta.url))
const repoRoot = path.resolve(__dirname, '../..')

const resolveBinary = (): string => {
  if (process.env.BUH_E2E_BIN) {
    return path.resolve(process.env.BUH_E2E_BIN)
  }

  const candidates = [
    path.join(repoRoot, 'target/dx/buh/debug/web/buh'),
    path.join(repoRoot, 'target/dx/buh/debug/web/server'),
    path.join(repoRoot, 'target/dx/buh/release/web/buh'),
    path.join(repoRoot, 'target/dx/buh/release/web/server'),
  ]

  for (const candidate of candidates) {
    if (fs.existsSync(candidate)) {
      return candidate
    }
  }

  throw new Error('Built buh web binary not found. Run `just web build` before `just web e2e`.')
}

const resolveChromiumExecutable = (): string | undefined => {
  if (process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH) {
    return process.env.PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH
  }

  const cacheDir =
    process.env.PLAYWRIGHT_BROWSERS_PATH ?? path.join(os.homedir(), '.cache', 'ms-playwright')

  if (fs.existsSync(cacheDir)) {
    const entries = fs.readdirSync(cacheDir).sort().reverse()
    for (const entry of entries) {
      if (entry.startsWith('chromium_headless_shell-')) {
        const bin = path.join(
          cacheDir,
          entry,
          'chrome-headless-shell-linux64',
          'chrome-headless-shell',
        )
        if (fs.existsSync(bin)) {
          return bin
        }
      }
      if (entry.startsWith('chromium-')) {
        const bin = path.join(cacheDir, entry, 'chrome-linux64', 'chrome')
        if (fs.existsSync(bin)) {
          return bin
        }
      }
    }
  }

  return undefined
}

const bin = resolveBinary()
const executablePath = resolveChromiumExecutable()
const port = Number(process.env.BUH_E2E_PORT ?? '18080')
const internalPort = Number(process.env.BUH_E2E_INTERNAL_PORT ?? String(port + 1))

export default defineConfig({
  testDir: './tests',
  fullyParallel: false,
  workers: 1,
  timeout: 60_000,
  reporter: 'list',
  use: {
    baseURL: `http://127.0.0.1:${port}`,
    viewport: { width: 1440, height: 900 },
    ...(executablePath ? { launchOptions: { executablePath } } : {}),
  },
  webServer: {
    command: `"${bin}"`,
    cwd: path.dirname(bin),
    env: {
      ...process.env,
      IP: '127.0.0.1',
      PORT: String(port),
      BUH_BACKEND: 'memory',
      BUH_NODES__API_ENABLED: 'true',
      BUH_COOKIE_SECURE: 'false',
      BUH_PUBLIC_BASE_URL: `http://127.0.0.1:${port}`,
      BUH_INTERNAL_BIND: `127.0.0.1:${internalPort}`,
      OTEL_SDK_DISABLED: 'true',
    },
    url: `http://127.0.0.1:${port}/ready`,
    reuseExistingServer: false,
    timeout: 30_000,
  },
  projects: [{ name: 'chromium', use: { ...devices['Desktop Chrome'] } }],
})
