import { expect, test } from '@playwright/test'

test.describe('buh Edge Console E2E', () => {
  test('auth, theme toggle, sidebar navigation, visual/code editors, catalog paste import, and device lifecycle', async ({
    page,
  }) => {
    const runtimeErrors: string[] = []
    page.on('pageerror', (err) => {
      runtimeErrors.push(`pageerror: ${err.message}`)
    })
    page.on('console', (msg) => {
      const text = msg.text()
      if (text.includes('wasm-bindgen') || text.includes('Error deserializing data')) {
        runtimeErrors.push(`console.${msg.type()}: ${text}`)
      }
    })

    // 1. Login screen & clean prose (no Vault leak)
    await page.goto('/console')
    await expect(page.getByRole('heading', { name: 'Edge console' })).toBeVisible()
    await expect(page.getByLabel('Username')).toBeVisible()
    await expect(page.getByLabel('Password')).toBeVisible()
    await expect(page.getByText(/Vault/i)).toHaveCount(0)

    // Invalid login fails cleanly
    await page.getByLabel('Password').fill('wrong-password')
    await page.getByRole('button', { name: 'Sign in' }).click()
    await expect(page.getByRole('alert')).toContainText('Invalid username or password')

    // Valid login succeeds and mounts Overview dashboard + sidebar navigation + topbar breadcrumb
    await page.getByLabel('Password').fill('dev-password')
    await page.getByRole('button', { name: 'Sign in' }).click()
    const breadcrumb = page.getByRole('navigation', { name: 'Breadcrumb' })
    await expect(breadcrumb).toContainText('Console')
    await expect(breadcrumb.getByRole('heading', { name: 'Overview' })).toBeVisible()
    await expect(page.locator('header').getByRole('button', { name: 'Sync edges' })).toBeVisible()
    await expect(page.locator('header').getByRole('button', { name: 'Add device' })).toBeVisible()
    await expect(page.getByRole('region', { name: 'Fleet telemetry' })).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Edge fleet & sync' })).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Recent device check-ins' })).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Rule bundles' })).toBeVisible()
    await expect(page.getByRole('link', { name: 'Overview', exact: true })).toBeVisible()
    await expect(page.getByRole('link', { name: 'Devices', exact: true })).toBeVisible()
    await expect(page.getByRole('link', { name: 'Rule bundles', exact: true })).toBeVisible()
    await expect(page.getByRole('link', { name: 'Rule sets', exact: true })).toBeVisible()
    await expect(page.getByRole('link', { name: 'Edge nodes & sync', exact: true })).toBeVisible()

    // 2. Light / Dark / System theme toggle persists across reload
    await page.getByRole('radio', { name: 'Light theme' }).click()
    await expect
      .poll(() =>
        page.evaluate(() => ({
          pref: localStorage.getItem('buh-theme'),
          dark: document.documentElement.classList.contains('dark'),
        })),
      )
      .toEqual({ pref: 'light', dark: false })

    await page.reload()
    await expect(breadcrumb.getByRole('heading', { name: 'Overview' })).toBeVisible()
    const afterReloadLight = await page.evaluate(() => ({
      pref: localStorage.getItem('buh-theme'),
      dark: document.documentElement.classList.contains('dark'),
    }))
    expect(afterReloadLight).toEqual({ pref: 'light', dark: false })

    await page.getByRole('radio', { name: 'Dark theme' }).click()
    await expect
      .poll(() => page.evaluate(() => document.documentElement.classList.contains('dark')))
      .toBe(true)

    // 3. Dedicated Edge Node pages, directly visible protocol control fields & Runtime Sync timestamp
    await page.getByRole('link', { name: 'Edge nodes & sync' }).click()
    await expect(breadcrumb.getByRole('heading', { name: 'Edge nodes & sync' })).toBeVisible()
    await expect(page.locator('header').getByRole('button', { name: 'Sync edges' })).toBeVisible()
    await expect(page.getByText(/Infisical|Terraform/i)).toHaveCount(0)

    await page.locator('header').getByRole('button', { name: 'Add node' }).click()
    await expect(page).toHaveURL(/\/console\/nodes\/new$/)
    await expect(breadcrumb).toContainText('New node')
    await expect(page.getByRole('dialog')).toHaveCount(0)

    // Protocol edge-control fields are directly visible without expanding any collapsible
    await expect(page.getByLabel('Control API address')).toBeVisible()
    await expect(page.getByLabel('Inbound tag')).toBeVisible()
    await expect(page.getByLabel('Traffic Stats API address')).toBeVisible()

    await page.getByLabel('Node ID').fill('edge-us-1')
    await page.getByLabel('Region / proxy code').fill('us')
    await page.getByLabel('Display label').fill('US East')
    await page.getByLabel('Public host or IP').fill('203.0.113.42')
    await page.getByLabel('Reality SNI').fill('www.example.com')
    await page.getByLabel('Inbound tag').fill('vless-main')
    await page.getByLabel('TLS SNI').fill('sync.example.com')

    await page.locator('header').getByRole('button', { name: 'Add node' }).click()
    await expect(page).toHaveURL(/\/console\/nodes\/edge-us-1$/)
    await expect(page.getByRole('alert')).toContainText('Added node `US East`.')
    await expect(page.getByRole('region', { name: 'Node overview' })).toContainText('203.0.113.42')
    await expect(page.getByLabel('Inbound tag')).toHaveValue('vless-main')

    await breadcrumb.getByRole('link', { name: 'Edge nodes & sync' }).click()
    await expect(page).toHaveURL(/\/console\/nodes$/)
    await expect(page.getByText('203.0.113.42')).toBeVisible()
    await expect(page.getByRole('columnheader', { name: 'Source' })).toBeVisible()
    await expect(page.getByRole('img', { name: /Active — manual node/ })).toBeVisible()
    await expect(page.locator('[role="tooltip"]', { hasText: 'Xray VLESS-REALITY' })).toHaveCount(1)
    await expect(page.locator('[role="tooltip"]', { hasText: 'Hysteria 2' })).toHaveCount(1)

    await page.locator('header').getByRole('button', { name: 'Sync edges' }).click()
    await expect(page.getByRole('alert')).toContainText('Edge reconciliation completed.')

    // 4. Rule Bundles: 1A Pipeline Index -> 1B Full-Width Studio + Live DSL + Paste import
    await page.getByRole('link', { name: 'Rule bundles' }).click()
    await expect(breadcrumb.getByRole('heading', { name: 'Rule bundles' })).toBeVisible()

    await page.locator('header').getByRole('button', { name: 'New bundle' }).click()
    await expect(page).toHaveURL(/\/console\/bundles\/new$/)
    await expect(breadcrumb).toContainText('New bundle')

    await page.getByPlaceholder('ai-dev').fill('e2e-rules')
    await page.getByPlaceholder('AI & Dev Tools').fill('E2E Rules')

    await page.getByRole('radio', { name: 'Light theme' }).click()

    // Build compound rule visually in Studio split mode and confirm live synced DSL updates immediately
    await page.getByRole('button', { name: 'Add rule', exact: true }).click()
    await expect(page.getByRole('group', { name: 'Editing rule 1', exact: true })).toHaveCSS(
      'background-color',
      'rgb(255, 255, 255)',
    )
    await page.getByRole('button', { name: 'Reject' }).click()
    await page.getByRole('combobox', { name: 'Condition type' }).first().click()
    await page.getByRole('option', { name: 'Network protocol' }).click()
    await expect(page.getByRole('combobox', { name: 'Condition type' }).first()).toContainText(
      'Network protocol',
    )
    await expect(page.getByRole('combobox', { name: 'Network protocol' }).first()).toContainText(
      'udp',
    )
    await page.getByRole('button', { name: '+ AND' }).click()
    await page.getByRole('combobox', { name: 'Condition type' }).nth(1).click()
    await page.getByRole('option', { name: 'Destination port' }).click()
    await page.getByPlaceholder('443 or 8000-8080').fill('443')

    const dslInput = page.getByLabel('Bundle routing rules')
    await expect(dslInput).toContainText(/network:udp && dst-port:443 => reject/)

    // Toggle the on-wire LogicFlow connector pill (AND -> OR -> AND) and verify live DSL sync
    await page.getByRole('button', { name: /Click to switch group from ALL/ }).click()
    await expect(dslInput).toContainText(/network:udp \|\| dst-port:443 => reject/)
    await page.getByRole('button', { name: /Click to switch group from ANY/ }).click()
    await expect(dslInput).toContainText(/network:udp && dst-port:443 => reject/)

    // Collapse to scannable Clause Ledger row and verify drag handle gating before re-expanding
    await page.getByRole('button', { name: 'Done', exact: true }).click()
    const collapsedRule = page.getByRole('button', { name: 'Edit rule 1' })
    await expect(collapsedRule).toHaveCSS('background-color', 'rgb(255, 255, 255)')
    await expect(collapsedRule).toContainText('udp')
    await expect(collapsedRule).toContainText('443')
    const ruleWrapper = collapsedRule.locator('..')
    await expect(ruleWrapper).toHaveAttribute('draggable', 'false')
    const dragGrip = collapsedRule.getByTitle('Drag to reorder')
    await dragGrip.dispatchEvent('mousedown')
    await expect(ruleWrapper).toHaveAttribute('draggable', 'true')
    await dragGrip.dispatchEvent('mouseup')
    await expect(ruleWrapper).toHaveAttribute('draggable', 'false')
    await collapsedRule.click()
    await expect(page.getByRole('button', { name: 'Jump to code line 1' })).toBeVisible()

    const editorBar = page.locator('header')
    const report = page.getByLabel('Rule diagnostics')
    const warnings = report.getByRole('button', { name: /Warnings \(/ })

    // Verify RuleStudio layout switcher (Visual only -> Code only -> Split view) and URL query sync
    await page.getByRole('button', { name: 'Visual only' }).click()
    await expect(page).toHaveURL(/layout=visual/)
    await page.getByRole('button', { name: 'Jump to code line 1' }).click()
    await expect(page).toHaveURL(/\/console\/bundles\/new$/)
    await page.getByRole('button', { name: 'Code only' }).click()
    await expect(page).toHaveURL(/layout=code/)
    await page.getByRole('button', { name: 'Split view' }).click()
    await expect(page).toHaveURL(/\/console\/bundles\/new$/)

    const setDsl = async (text: string) => {
      await dslInput.click()
      await page.keyboard.press('ControlOrMeta+a')
      await page.keyboard.insertText(text)
    }

    // Hard syntax error blocks saving
    await setDsl('broken line without arrow')
    await page.locator('header').getByRole('button', { name: 'Save bundle' }).click()
    await expect(page.getByRole('alert')).toContainText(/Fix \d+ DSL error\(s\)/)

    // Semantic error shows live diagnostic and blocks saving
    await setDsl('ip-cidr:not-valid => direct')
    await warnings.click()
    await expect(report).toContainText('invalid CIDR')
    await expect(dslInput.locator('.cm-lintRange-error').first()).toBeVisible()
    await report.getByRole('switch').press('Escape')
    await page.locator('header').getByRole('button', { name: 'Save bundle' }).click()
    await expect(page.getByRole('alert')).toContainText('Fix 1 DSL error(s)')
    await expect(dslInput).toContainText(/ip-cidr:not-valid => direct/)

    // Valid compound DSL syncs immediately into the Clause Ledger and LogicFlow tree
    await setDsl(
      [
        'network:udp && dst-port:443 => reject',
        '(domain-suffix:openai.com || domain:chatgpt.com) && !ip-cidr:10.0.0.0/8,no-resolve => proxy',
      ].join('\n'),
    )
    const rule2Row = page.getByRole('button', { name: 'Edit rule 2' })
    await expect(rule2Row).toContainText('(2 · OR)')
    await expect(rule2Row).toContainText('outside range')
    await expect(rule2Row).toContainText('10.0.0.0/8')

    // Expand rule 2 in-place to verify nested LogicFlow Group, OR/AND wire connectors, and NOT polarity
    await rule2Row.click()
    await expect(page.locator('main')).toContainText('2 conditions · ANY')
    await expect(page.locator('main')).toContainText('OR')
    await expect(page.locator('main')).toContainText('AND')
    await expect(page.locator('main')).toContainText('NOT')

    // Expand all shows both rules' LogicFlow editors simultaneously
    await page.getByRole('button', { name: 'Expand all' }).click()
    await expect(page.getByRole('combobox', { name: 'Condition type' }).first()).toContainText(
      'Network protocol',
    )
    await expect(page.getByRole('combobox', { name: 'Network protocol' }).first()).toContainText(
      'udp',
    )
    await page.getByRole('button', { name: 'Collapse all' }).click()

    // Import remains available in the studio's overflow menu.
    await editorBar.getByRole('button', { name: 'More actions' }).click()
    await page.getByRole('menuitem', { name: 'Import' }).click()
    const importSheet = page.getByRole('dialog')
    await importSheet.getByRole('tab', { name: 'Paste text' }).click()
    await importSheet
      .locator('textarea')
      .fill("payload:\n  - '+.anthropic.com'\n  - 'DOMAIN,claude.ai'")
    await importSheet.getByRole('button', { name: 'Import rules' }).click()

    await expect(page.getByRole('alert')).toContainText('Imported 2 rule(s)')
    await page.locator('header').getByRole('button', { name: 'Save bundle' }).click()
    await expect(page).toHaveURL(/\/console\/bundles\/e2e-rules$/)
    await expect(page.getByRole('alert')).toContainText('Saved bundle `e2e-rules`.')
    await expect(breadcrumb).toContainText('E2E Rules')

    // The same compatibility warning is underlined even with the report closed.
    const markedRule = dslInput
      .locator('.cm-line')
      .filter({ hasText: 'network:udp' })
      .locator('.cm-lintRange-warning')
      .first()
    await expect(markedRule).toBeVisible()
    await warnings.click()
    await expect(report).toContainText('Happ')
    await expect(report).not.toContainText('rule-lowered')
    const warningLabel = await warnings.innerText()
    const showCompatibility = report.getByRole('switch', { name: 'Show compatibility warnings' })
    await showCompatibility.click()
    await expect(report).not.toContainText('Happ')
    await expect(markedRule).toHaveCount(0)
    await showCompatibility.click()
    await expect(markedRule).toBeVisible()
    await expect(warnings).toHaveText(warningLabel)
    await showCompatibility.press('Escape')
    await editorBar.getByRole('button', { name: 'Code only' }).click()
    await expect(warnings).toHaveText(warningLabel)

    // One history across panes, including undoing back to the saved baseline.
    await dslInput.click()
    await page.keyboard.press('ControlOrMeta+End')
    await page.keyboard.insertText('\ndomain:undo-check.example => direct')
    await expect(editorBar).toContainText('Unsaved')
    const editedWarnings = await warnings.innerText()
    await editorBar.getByRole('button', { name: 'Visual only' }).click()
    await expect(warnings).toHaveText(editedWarnings)
    const desktopViewport = page.viewportSize()!
    await page.setViewportSize({ width: 390, height: 844 })
    await expect(editorBar.getByRole('button', { name: 'Split view' })).toHaveCount(0)
    await expect(editorBar.getByRole('button', { name: 'Code only' })).toBeInViewport()
    await editorBar.getByRole('button', { name: 'Undo', exact: true }).click()
    await page.setViewportSize(desktopViewport)
    await expect(editorBar).not.toContainText('Unsaved')
    await editorBar.getByRole('button', { name: 'Redo', exact: true }).click()
    await expect(editorBar).toContainText('Unsaved')
    await editorBar.getByRole('button', { name: 'Undo', exact: true }).click()

    // Unsaved-changes guard triggers when modifying Settings and leaving Studio
    await page.locator('header').getByRole('button', { name: 'Settings' }).click()
    const settingsSheet = page.getByRole('dialog')
    await settingsSheet.getByLabel('Description').fill('Temporary unsaved note')
    await settingsSheet.getByRole('button', { name: 'Done' }).click()
    await expect(page.locator('header')).toContainText('Unsaved')
    await breadcrumb.getByRole('link', { name: 'Rule bundles' }).click()
    const leaveDialog = page.getByRole('alertdialog')
    await expect(leaveDialog).toContainText('Discard unsaved changes?')
    await leaveDialog.getByRole('button', { name: 'Discard & leave' }).click()

    // Bundles index shows the saved bundle, clean default-direct fallback copy, and topbar Host Tester
    await expect(page).toHaveURL(/\/console\/bundles$/)
    const bundlesTable = page.getByRole('table', { name: 'Rule bundles' })
    await expect(bundlesTable).toContainText('E2E Rules')
    await expect(page.locator('main')).not.toContainText('device routing mode')
    await expect(page.locator('main')).not.toContainText('ru-bypass')
    await expect(page.locator('main')).not.toContainText('proxy-all')
    const hostTester = page
      .locator('header')
      .getByLabel('Test host or domain against routing pipeline')
    await hostTester.fill('unmatched.example')
    await expect(page.getByRole('status')).toContainText('defaults to direct')
    await expect(page).toHaveURL(/probe=unmatched\.example/)
    await hostTester.fill('api.openai.com')
    await expect(page.getByRole('status')).toContainText('E2E Rules')
    await expect(page.getByRole('status')).toContainText('Proxy')

    // 5. Rule Sets panel supports authoring headless rule sets and browsing catalogs
    await page.getByRole('link', { name: 'Rule sets' }).click()
    await expect(breadcrumb.getByRole('heading', { name: 'Rule sets' })).toBeVisible()
    await expect(page.locator('header').getByRole('button', { name: 'New rule set' })).toBeVisible()
    await expect(
      page.locator('header').getByRole('button', { name: 'Browse catalogs' }),
    ).toBeVisible()

    // Command palette opens from sidebar Quick jump and navigates to Devices
    await page.getByRole('button', { name: /Quick jump/ }).click()
    const cmdDialog = page.getByRole('dialog', { name: 'Command palette' })
    await expect(cmdDialog).toBeVisible()
    await cmdDialog.getByRole('textbox', { name: 'Search commands' }).fill('Devices')
    await cmdDialog
      .getByRole('button', { name: /Devices/ })
      .first()
      .click()
    await expect(breadcrumb.getByRole('heading', { name: 'Devices' })).toBeVisible()

    // 6. Verify Console breadcrumb navigates to Overview with live node/bundle summaries, then create device
    await breadcrumb.getByRole('link', { name: 'Console' }).click()
    await expect(breadcrumb.getByRole('heading', { name: 'Overview' })).toBeVisible()
    await expect(page.getByRole('table', { name: 'Edge fleet and sync' })).toContainText('US East')
    await expect(page.getByRole('region', { name: 'Rule bundles' })).toContainText('E2E Rules')
    // Timestamp renders semantic <time> element instead of raw nanosecond string
    const syncTime = page.locator('time').first()
    await expect(syncTime).toBeVisible()
    await expect(syncTime).not.toContainText(/\+00:00/)
    await page.locator('header').getByRole('button', { name: 'Add device' }).click()
    await expect(page).toHaveURL(/\/console\/devices\/new$/)
    await expect(breadcrumb).toContainText('New device')

    // Screen 1: General (Select for Client format & Device preset)
    await page.getByPlaceholder('e.g. desktop-win, pixel-phone').fill('e2e-laptop')
    await expect(page.getByLabel('Device preset')).toContainText('Desktop')
    await page.getByLabel('Device preset').click()
    await page.getByRole('option', { name: 'Mobile' }).click()
    await expect(page.getByLabel('Device preset')).toContainText('Mobile')

    await page.getByRole('button', { name: 'Next: Nodes' }).click()

    // Screen 2: Nodes (reuses Edge nodes DataTable)
    await expect(editorBar.getByRole('button', { name: 'Visual only' })).toHaveCount(0)
    const deviceNodesTable = page.getByRole('table', { name: 'Edge nodes' })
    await expect(deviceNodesTable).toBeVisible()
    expect((await deviceNodesTable.boundingBox())!.width).toBeLessThan(
      (await editorBar.boundingBox())!.width,
    )
    await expect(deviceNodesTable).toContainText('US East')
    await expect(deviceNodesTable).toContainText('203.0.113.42')
    const usEastCheckbox = deviceNodesTable.getByRole('checkbox', {
      name: 'Select US East',
    })
    await expect(usEastCheckbox).toHaveAttribute('aria-checked', 'false')
    await usEastCheckbox.click()
    await expect(usEastCheckbox).toHaveAttribute('aria-checked', 'true')
    await expect(page.getByText('1 selected')).toBeVisible()
    await page.getByRole('button', { name: 'Use all nodes' }).click()
    await expect(usEastCheckbox).toHaveAttribute('aria-checked', 'false')

    await page.getByRole('button', { name: 'Next: Routing rules' }).click()

    // Screen 3: Unified Routing Rules (visual @bundle include picker + DSL code sync)
    await expect(page.getByRole('heading', { name: 'Routing rules' })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Add rule' })).toBeVisible()
    const shellBounds = await editorBar.boundingBox()
    const routingBounds = await report.boundingBox()
    expect(routingBounds!.x).toBe(shellBounds!.x)
    expect(routingBounds!.width).toBe(shellBounds!.width)
    const includeBundle = page.getByRole('button', { name: 'Include bundle' })
    await includeBundle.click()
    const searchBundles = page.getByRole('searchbox', { name: 'Search bundles' })
    await expect(searchBundles).toBeFocused()
    await searchBundles.fill('no-such-bundle')
    await expect(page.getByText('No matching bundles')).toBeVisible()
    await searchBundles.fill('@e2e-ru')
    await page.getByRole('button', { name: /E2E Rules/ }).click()
    await includeBundle.click()
    await expect(page.getByRole('button', { name: /E2E Rules.*Included/ })).toBeDisabled()
    await searchBundles.press('Escape')
    await warnings.click()
    await expect(report).not.toContainText('Happ')
    await report.getByRole('switch').press('Escape')
    const includedRow = page.getByLabel('Included bundle @e2e-rules')
    await expect(includedRow).toHaveCSS('background-color', 'rgb(255, 255, 255)')
    await expect(includedRow).toContainText('@e2e-rules')
    await expect(includedRow.locator('..')).toHaveAttribute('draggable', 'false')
    await page.getByRole('button', { name: 'Code only' }).click()
    await expect(page.getByLabel('Device routing rules')).toContainText('use e2e-rules')
    await expect(page.getByLabel('Device routing rules')).toContainText('@e2e-rules')
    await page.getByRole('button', { name: 'Visual only' }).click()
    await page.getByRole('button', { name: 'Create device' }).click()

    await expect(page.getByRole('alert')).toContainText('Saved device `e2e-laptop`.')
    await expect(page.getByRole('heading', { name: 'Device `e2e-laptop` is ready' })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Copy' })).toBeVisible()
    await page.getByRole('button', { name: 'Back to devices' }).click()
    await expect(page).toHaveURL(/\/console\/devices$/)

    // Reworked DataTable: separate Client column, minimal Bundles column, no (disabled) text
    const devicesTable = page.getByRole('table', { name: 'Devices' })
    await expect(devicesTable.getByRole('columnheader', { name: 'Client' })).toBeVisible()
    await expect(devicesTable).toContainText('e2e-laptop')
    await expect(devicesTable).toContainText('mihomo')
    await expect(devicesTable).toContainText('1 bundle')
    await expect(page.getByText('Mobile', { exact: true })).toBeVisible()

    // Hard reload while authenticated with CIDR rules in state exercises CBOR SSR -> WASM hydration
    await page.reload({ waitUntil: 'networkidle' })
    await expect(breadcrumb.getByRole('heading', { name: 'Devices' })).toBeVisible()
    await expect(page.getByText('Mobile', { exact: true })).toBeVisible()

    // Disabling a device uses Switch + muted row without "(disabled)" suffix
    const toggleSwitch = page.getByRole('switch', { name: 'Toggle e2e-laptop' })
    await toggleSwitch.click()
    await expect(toggleSwitch).toHaveAttribute('aria-checked', 'false')
    await expect(devicesTable).not.toContainText('(disabled)')
    await toggleSwitch.click()
    await expect(toggleSwitch).toHaveAttribute('aria-checked', 'true')

    // Fair-queues FilterBar + URL query persistence on Devices table
    await page.getByRole('button', { name: 'Filters' }).click()
    await page.getByRole('button', { name: 'Add filter' }).click()
    await page.getByRole('menuitem', { name: 'Client', exact: true }).click()
    await page.getByRole('menuitemcheckbox', { name: 'mihomo' }).click()
    await page.keyboard.press('Escape')
    await expect(page).toHaveURL(/f=client\*in\*mihomo/)
    await page.getByRole('button', { name: 'Filters' }).click()
    await expect(page.getByRole('list', { name: 'Active filters' })).toContainText('mihomo')
    await page.getByRole('button', { name: 'Remove Client filter' }).click()
    await expect(page).toHaveURL(/\/console\/devices$/)

    // Clicking the row opens the dedicated multi-screen edit page
    await devicesTable.getByText('e2e-laptop').click()
    await expect(page).toHaveURL(/\/console\/devices\/.+/)
    await expect(breadcrumb).toContainText('e2e-laptop')
    await page.getByPlaceholder("Optional label (e.g. Alice's laptop)").fill('Work laptop')
    await page.getByRole('button', { name: 'Routing Rules' }).click()
    await expect(page).toHaveURL(/step=routing-rules/)
    await expect(page.getByRole('heading', { name: 'Routing rules' })).toBeVisible()
    await expect(page.getByLabel('Included bundle @e2e-rules')).toBeVisible()
    await page.locator('header').getByRole('button', { name: 'Save changes' }).click()
    await expect(page.getByRole('alert')).toContainText('Saved device `e2e-laptop`.')
    await breadcrumb.getByRole('link', { name: 'Devices' }).click()
    await expect(page).toHaveURL(/\/console\/devices$/)
    await expect(devicesTable).toContainText('Work laptop')

    // Preview config via frosted actions menu includes the lowered Mihomo AND rule + implicit MATCH,DIRECT
    await page.getByRole('button', { name: 'More actions for e2e-laptop' }).click()
    await page.getByRole('menuitem', { name: 'Preview config' }).click()
    const previewDialog = page.getByRole('dialog')
    await expect(previewDialog.locator('.cm-scroller')).toBeVisible()
    // CM6 virtualizes off-screen lines, so scroll to the rules section at the bottom of the YAML preview.
    await previewDialog.locator('.cm-scroller').evaluate((el) => {
      el.scrollTop = el.scrollHeight
    })
    await expect(previewDialog).toContainText('AND,((NETWORK,udp),(DST-PORT,443)),REJECT')
    await expect(previewDialog).toContainText('DOMAIN-SUFFIX,anthropic.com')
    await expect(previewDialog).toContainText('MATCH,DIRECT')
    await expect(previewDialog.getByRole('button', { name: 'Copy YAML' })).toBeVisible()
    await previewDialog.getByRole('button', { name: 'Close' }).first().click()

    // Share sheet shows clean prose without /p/ route leak, and Copy toast auto-dismisses after closing sheet
    await page.getByRole('button', { name: 'Share / QR' }).click()
    const shareDialog = page.getByRole('dialog')
    await expect(shareDialog).toContainText(
      'Import this URL in a supported VPN client. Direct browser requests are rejected with 404.',
    )
    await expect(shareDialog).not.toContainText('/p/ returns 404')
    const copyBtn = shareDialog.getByRole('button', { name: 'Copy' })
    await expect(copyBtn).toBeVisible()
    await copyBtn.click()
    await shareDialog.getByRole('button', { name: 'Close' }).first().click()
    const copyToast = page
      .getByRole('alert')
      .filter({ hasText: 'Copied subscription URL to clipboard.' })
    await expect(copyToast).toBeVisible()
    await expect(copyToast).toHaveCount(0, { timeout: 7000 })

    // Verify Overview reflects live device check-ins, Client mix, and 1-click QR sheet
    await page.getByRole('link', { name: 'Overview' }).click()
    await expect(page).toHaveURL(/\/console$/)
    const recentDevices = page.getByRole('region', {
      name: 'Recent device check-ins',
    })
    await expect(recentDevices).toContainText('e2e-laptop')
    await expect(recentDevices).toContainText('mihomo')
    await recentDevices.getByRole('button', { name: 'Share QR for e2e-laptop' }).click()
    const dashShareDialog = page.getByRole('dialog')
    await expect(dashShareDialog).toContainText('Subscription: e2e-laptop')
    await dashShareDialog.getByRole('button', { name: 'Close' }).first().click()
    await page.getByRole('link', { name: 'All devices' }).click()
    await expect(page).toHaveURL(/\/console\/devices$/)

    // Delete device requires AlertDialog confirmation, then emits toast alert & sign out
    await page.getByRole('button', { name: 'More actions for e2e-laptop' }).click()
    await page.getByRole('menuitem', { name: 'Delete' }).click()
    const confirmDialog = page.getByRole('alertdialog')
    await expect(confirmDialog).toContainText('Delete device `e2e-laptop`?')
    await confirmDialog.getByRole('button', { name: 'Delete device' }).click()
    await expect(page.getByRole('alert')).toContainText('Deleted device `e2e-laptop`.')

    await page.getByRole('button', { name: 'Sign out' }).click()
    await expect(page.getByRole('button', { name: 'Sign in' })).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Edge console' })).toBeVisible()

    expect(runtimeErrors).toEqual([])
  })

  test('collapsible sidebar, standalone rule set & node pages, unsaved guard (links/back/sign-out), and entity Quick Jump', async ({
    page,
  }) => {
    const runtimeErrors: string[] = []
    page.on('pageerror', (err) => {
      runtimeErrors.push(`pageerror: ${err.message}`)
    })
    page.on('console', (msg) => {
      const text = msg.text()
      if (text.includes('wasm-bindgen') || text.includes('Error deserializing data')) {
        runtimeErrors.push(`console.${msg.type()}: ${text}`)
      }
    })

    // Sign in
    await page.goto('/console')
    await page.getByLabel('Username').fill('admin')
    await page.getByLabel('Password').fill('dev-password')
    await page.getByRole('button', { name: 'Sign in' }).click()
    const breadcrumb = page.getByRole('navigation', { name: 'Breadcrumb' })
    await expect(breadcrumb.getByRole('heading', { name: 'Overview' })).toBeVisible()

    // 1. Collapsible sidebar toggles persist in localStorage across reload
    const toggleRuleSets = page.getByRole('button', { name: 'Toggle Rule sets' })
    const toggleNodes = page.getByRole('button', {
      name: 'Toggle Edge nodes & sync',
    })
    await expect(toggleRuleSets).toHaveAttribute('aria-expanded', 'false')
    await toggleRuleSets.click()
    await expect(toggleRuleSets).toHaveAttribute('aria-expanded', 'true')
    await expect(
      page.locator('#sidebar-group-rule-sets').getByRole('link', {
        name: 'New rule set',
      }),
    ).toBeVisible()

    await expect
      .poll(() =>
        page.evaluate(() => {
          const raw = localStorage.getItem('buh-sidebar-sections')
          return raw ? JSON.parse(raw) : null
        }),
      )
      .toMatchObject({ 'rule-sets': true })

    await page.reload()
    await expect(breadcrumb.getByRole('heading', { name: 'Overview' })).toBeVisible()
    await expect(toggleRuleSets).toHaveAttribute('aria-expanded', 'true')
    await expect(toggleNodes).toHaveAttribute('aria-expanded', 'false')

    // 2. Standalone /console/rule-sets/new + Origin Select draft preservation + RuleSet CodeEditor
    await page
      .locator('#sidebar-group-rule-sets')
      .getByRole('link', { name: 'New rule set' })
      .click()
    await expect(page).toHaveURL(/\/console\/rule-sets\/new$/)
    await expect(breadcrumb).toContainText('New rule set')

    await page.getByLabel('Slug').fill('e2e-trackers')
    await page.getByLabel('Display name').fill('E2E Trackers')
    await page.getByLabel('Description').fill('Headless ad & tracker blocklist')

    // Origin Select toggles between Authored and Synced while preserving draft text
    const originSelect = page.getByRole('combobox', { name: 'Origin' })
    await expect(originSelect).toContainText('Authored (.buh matchers)')

    const rsEditor = page.getByLabel('Rule set matchers DSL')
    await rsEditor.click()
    await page.keyboard.type('domain-suffix:ads.example => proxy')
    await expect(page.locator('main')).toContainText('1 error(s)')

    // Switch to Synced feed and type a URL, then switch back to Authored and confirm draft survived
    await originSelect.click()
    await page.getByRole('option', { name: 'Synced HTTPS feed' }).click()
    await expect(originSelect).toContainText('Synced HTTPS feed')
    await page.getByLabel('Feed URL').fill('https://example.com/rules/trackers.txt')
    await originSelect.click()
    await page.getByRole('option', { name: 'Authored (.buh matchers)' }).click()
    await expect(rsEditor).toContainText('domain-suffix:ads.example => proxy')

    // Fix invalid action syntax into valid headless matchers and format
    await rsEditor.click()
    await page.keyboard.press('ControlOrMeta+a')
    await page.keyboard.type(
      'domain-suffix:doubleclick.net\ndomain:pixel.example.org\nip-cidr:198.51.100.0/24',
    )
    await expect(page.locator('main')).toContainText('Valid · 3 matchers')
    await page.getByRole('button', { name: 'Format' }).click()

    await page.locator('header').getByRole('button', { name: 'Create rule set' }).click()
    await expect(page).toHaveURL(/\/console\/rule-sets\/e2e-trackers$/)
    await expect(page.getByRole('alert')).toContainText('Saved rule set `@e2e-trackers`.')

    // Detail page shows telemetry + dedicated full-document Contents IDE route
    await expect(page.locator('main')).toContainText('Canonical matchers')
    await expect(page.locator('main')).toContainText('doubleclick.net')

    await page.locator('header').getByRole('button', { name: 'Inspect contents' }).click()
    await expect(page).toHaveURL(/\/console\/rule-sets\/e2e-trackers\/contents$/)
    await expect(breadcrumb).toContainText('Contents')
    const contentsEditor = page.getByLabel('Compiled contents of @e2e-trackers')
    await expect(contentsEditor).toContainText('domain-suffix:doubleclick.net')
    await expect(contentsEditor).toContainText('198.51.100.0/24')

    // Switch compiled output formats (Mihomo & sing-box JSON) and open native CM6 search
    await page.getByRole('button', { name: 'sing-box (.json)' }).click()
    await expect(contentsEditor).toContainText('"domain_suffix"')
    await page.getByRole('button', { name: 'Canonical (.buh)' }).click()
    await expect(contentsEditor).toContainText('domain-suffix:doubleclick.net')
    await page.locator('header').getByRole('button', { name: 'Find' }).click()
    await expect(page.locator('.cm-search')).toBeVisible()

    // Return to rule set detail page via breadcrumb link
    await breadcrumb.getByRole('link', { name: 'E2E Trackers' }).click()
    await expect(page).toHaveURL(/\/console\/rule-sets\/e2e-trackers$/)

    // Sidebar lists the newly created rule set under Rule sets
    await expect(
      page.locator('#sidebar-group-rule-sets').getByRole('link', { name: 'E2E Trackers' }),
    ).toBeVisible()

    // 3. Centralized unsaved-changes guard on SPA link, browser Back, and Sign out
    await page.getByLabel('Description').fill('Unsaved description edit')
    await expect(page.locator('header')).toContainText('Unsaved')

    // 3a. Sidebar <Link> blocked -> Keep editing stays on page
    await page.getByRole('link', { name: 'Overview', exact: true }).click()
    const navDialog = page.getByRole('alertdialog')
    await expect(navDialog).toContainText('Discard unsaved changes?')
    await navDialog.getByRole('button', { name: 'Keep editing' }).click()
    await expect(navDialog).toHaveCount(0)
    await expect(page).toHaveURL(/\/console\/rule-sets\/e2e-trackers$/)
    await expect(page.getByLabel('Description')).toHaveValue('Unsaved description edit')

    // 3b. Browser Back blocked -> URL restored -> Keep editing stays
    await page.goBack()
    await expect(navDialog).toContainText('Discard unsaved changes?')
    await expect(page).toHaveURL(/\/console\/rule-sets\/e2e-trackers$/)
    await navDialog.getByRole('button', { name: 'Keep editing' }).click()
    await expect(navDialog).toHaveCount(0)

    // 3c. Sign out blocked -> Keep editing stays signed in
    await page.getByRole('button', { name: 'Sign out' }).click()
    await expect(navDialog).toContainText('Discard unsaved changes and sign out?')
    await navDialog.getByRole('button', { name: 'Keep editing' }).click()
    await expect(navDialog).toHaveCount(0)
    await expect(page).toHaveURL(/\/console\/rule-sets\/e2e-trackers$/)

    // 3d. Browser Back confirmed -> leaves cleanly
    await page.goBack()
    await expect(navDialog).toContainText('Discard unsaved changes?')
    await navDialog.getByRole('button', { name: 'Discard & leave' }).click()
    await expect(navDialog).toHaveCount(0)
    await expect(page).not.toHaveURL(/\/console\/rule-sets\/e2e-trackers$/)

    // 4. Standalone Edge Node detail page (/console/nodes/:id) + dirty navigation guard
    await page.goto('/console/nodes/edge-us-1')
    await page.waitForFunction(() =>
      Boolean((window as unknown as Record<string, unknown>).__buhNavGuardClick),
    )
    await expect(page).toHaveURL(/\/console\/nodes\/edge-us-1$/)
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await expect(breadcrumb).toContainText('US East')
    await expect(page.getByRole('region', { name: 'Node overview' })).toContainText('edge-us-1')
    // Active route auto-expands Edge nodes & sync section in sidebar
    await expect(toggleNodes).toHaveAttribute('aria-expanded', 'true')
    await expect(
      page.locator('#sidebar-group-nodes').getByRole('link', { name: 'US East' }),
    ).toBeVisible()

    // Edit on node detail page and attempt to leave via breadcrumb -> guard dialog intercepts
    await page.getByLabel('Display label').fill('US East Dirty')
    await expect(page.locator('header')).toContainText('Unsaved')
    await breadcrumb.getByRole('link', { name: 'Edge nodes & sync' }).click()
    await expect(navDialog).toContainText('Discard unsaved changes?')
    await navDialog.getByRole('button', { name: 'Keep editing' }).click()
    await expect(page).toHaveURL(/\/console\/nodes\/edge-us-1$/)
    await expect(page.getByLabel('Display label')).toHaveValue('US East Dirty')

    await breadcrumb.getByRole('link', { name: 'Edge nodes & sync' }).click()
    await expect(navDialog).toContainText('Discard unsaved changes?')
    await navDialog.getByRole('button', { name: 'Discard & leave' }).click()
    await expect(page).toHaveURL(/\/console\/nodes$/)

    // 5. Upgraded Quick Jump: Ctrl/Cmd+K toggle open & closed + jump directly to concrete entities
    await page.keyboard.press('Control+k')
    const cmdDialog = page.getByRole('dialog', { name: 'Command palette' })
    await expect(cmdDialog).toBeVisible()
    await page.keyboard.press('Control+k')
    await expect(cmdDialog).toHaveCount(0)

    // Jump directly to rule set by slug/name
    await page.keyboard.press('Control+k')
    await expect(cmdDialog).toBeVisible()
    await cmdDialog.getByRole('textbox', { name: 'Search commands' }).fill('e2e-trackers')
    await cmdDialog.getByRole('button', { name: /E2E Trackers/ }).click()
    await expect(page).toHaveURL(/\/console\/rule-sets\/e2e-trackers$/)

    // Jump directly to edge node by label
    await page.keyboard.press('Control+k')
    await cmdDialog.getByRole('textbox', { name: 'Search commands' }).fill('US East')
    await cmdDialog.getByRole('button', { name: /US East/ }).click()
    await expect(page).toHaveURL(/\/console\/nodes\/edge-us-1$/)
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await expect(page.getByLabel('Display label')).toHaveValue('US East')

    await page.getByRole('button', { name: 'Sign out' }).click()
    await expect(page.getByRole('button', { name: 'Sign in' })).toBeVisible()

    expect(runtimeErrors).toEqual([])
  })

  test('direct sibling-to-sibling navigation across sidebar submenus and Quick Jump remounts detail pages cleanly', async ({
    page,
  }) => {
    const runtimeErrors: string[] = []
    page.on('pageerror', (err) => {
      runtimeErrors.push(`pageerror: ${err.message}`)
    })
    page.on('console', (msg) => {
      const text = msg.text()
      if (text.includes('wasm-bindgen') || text.includes('Error deserializing data')) {
        runtimeErrors.push(`console.${msg.type()}: ${text}`)
      }
    })

    // Sign in
    await page.goto('/console')
    await page.getByLabel('Username').fill('admin')
    await page.getByLabel('Password').fill('dev-password')
    await page.getByRole('button', { name: 'Sign in' }).click()
    const breadcrumb = page.getByRole('navigation', { name: 'Breadcrumb' })
    const sidebar = page.getByRole('complementary', {
      name: 'Primary navigation',
    })
    await expect(breadcrumb.getByRole('heading', { name: 'Overview' })).toBeVisible()

    // 1. Devices: create two devices and switch directly between them via sidebar submenu
    for (const [name, note] of [
      ['nav-gaming-pc', 'Gaming rig'],
      ['nav-macbook-pro', 'MacBook work'],
    ] as const) {
      await sidebar.getByRole('link', { name: 'Devices', exact: true }).click()
      await expect(page).toHaveURL(/\/console\/devices$/)
      await page.locator('header').getByRole('button', { name: 'Add device' }).click()
      await expect(page).toHaveURL(/\/console\/devices\/new$/)
      await page.getByLabel('Device name').fill(name)
      await page.getByLabel('Note').fill(note)
      await page.getByRole('button', { name: 'Next: Nodes' }).click()
      await page.getByRole('button', { name: 'Next: Routing rules' }).click()
      await page.getByRole('button', { name: 'Create device' }).click()
      await expect(page.getByRole('heading', { name: `Device \`${name}\` is ready` })).toBeVisible()
    }

    const devicesSubmenu = page.locator('#sidebar-group-devices')
    await devicesSubmenu.getByRole('link', { name: 'nav-gaming-pc' }).click()
    await expect(page).toHaveURL(/\/console\/devices\/.+/)
    await expect(breadcrumb).toContainText('nav-gaming-pc')
    await expect(page.getByLabel('Device name')).toHaveValue('nav-gaming-pc')
    await expect(page.getByLabel('Note')).toHaveValue('Gaming rig')

    const gamingUrl = page.url()
    await devicesSubmenu.getByRole('link', { name: 'nav-macbook-pro' }).click()
    await expect(page).not.toHaveURL(gamingUrl)
    await expect(breadcrumb).toContainText('nav-macbook-pro')
    await expect(page.getByLabel('Device name')).toHaveValue('nav-macbook-pro')
    await expect(page.getByLabel('Note')).toHaveValue('MacBook work')

    // Dirty device -> click sibling device -> Discard & leave loads sibling clean and re-arms guard
    await page.getByLabel('Note').fill('Dirty MacBook edit')
    await expect(page.locator('header')).toContainText('Unsaved')
    await devicesSubmenu.getByRole('link', { name: 'nav-gaming-pc' }).click()
    const navDialog = page.getByRole('alertdialog')
    await expect(navDialog).toContainText('Discard unsaved changes?')
    await navDialog.getByRole('button', { name: 'Discard & leave' }).click()
    await expect(breadcrumb).toContainText('nav-gaming-pc')
    await expect(page.getByLabel('Device name')).toHaveValue('nav-gaming-pc')
    await expect(page.getByLabel('Note')).toHaveValue('Gaming rig')
    await expect(page.locator('header')).not.toContainText('Unsaved')

    await page.getByLabel('Note').fill('Dirty gaming edit')
    await devicesSubmenu.getByRole('link', { name: 'nav-macbook-pro' }).click()
    await expect(navDialog).toContainText('Discard unsaved changes?')
    await navDialog.getByRole('button', { name: 'Discard & leave' }).click()
    await expect(breadcrumb).toContainText('nav-macbook-pro')
    await expect(page.getByLabel('Note')).toHaveValue('MacBook work')

    // 2. Rule bundles: switch directly between two bundles in sidebar + Duplicate bundle
    await sidebar.getByRole('link', { name: 'Rule bundles', exact: true }).click()
    await expect(page).toHaveURL(/\/console\/bundles$/)
    await page.locator('header').getByRole('button', { name: 'New bundle' }).click()
    await expect(page).toHaveURL(/\/console\/bundles\/new$/)
    await page.getByPlaceholder('ai-dev').fill('nav-bundle-b')
    await page.getByPlaceholder('AI & Dev Tools').fill('Nav Bundle B')
    await page.getByLabel('Bundle routing rules').click()
    await page.keyboard.insertText('domain:nav-b.example => direct')
    await page.locator('header').getByRole('button', { name: 'Save bundle' }).click()
    await expect(page).toHaveURL(/\/console\/bundles\/nav-bundle-b$/)
    await expect(breadcrumb).toContainText('Nav Bundle B')

    const bundlesSubmenu = page.locator('#sidebar-group-bundles')
    await bundlesSubmenu.getByRole('link', { name: 'E2E Rules' }).click()
    await expect(page).toHaveURL(/\/console\/bundles\/e2e-rules$/)
    await expect(breadcrumb).toContainText('E2E Rules')
    await expect(page.getByLabel('Bundle routing rules')).toContainText('anthropic.com')

    await bundlesSubmenu.getByRole('link', { name: 'Nav Bundle B' }).click()
    await expect(page).toHaveURL(/\/console\/bundles\/nav-bundle-b$/)
    await expect(breadcrumb).toContainText('Nav Bundle B')
    await expect(page.getByLabel('Bundle routing rules')).toContainText(
      'domain:nav-b.example => direct',
    )
    await expect(page.getByLabel('Bundle routing rules')).not.toContainText('anthropic.com')

    await page.locator('header').getByRole('button', { name: 'More actions' }).click()
    await page.getByRole('menuitem', { name: 'Duplicate bundle' }).click()
    await expect(page).toHaveURL(/\/console\/bundles\/nav-bundle-b-copy$/)
    await expect(breadcrumb).toContainText('Nav Bundle B (copy)')

    // 3. Rule sets: switch directly between two rule sets in sidebar (form + contents preview)
    await sidebar.getByRole('link', { name: 'Rule sets', exact: true }).click()
    await expect(page).toHaveURL(/\/console\/rule-sets$/)
    await page.locator('header').getByRole('button', { name: 'New rule set' }).click()
    await expect(page).toHaveURL(/\/console\/rule-sets\/new$/)
    await page.getByLabel('Slug').fill('nav-rs-b')
    await page.getByLabel('Display name').fill('Nav Rule Set B')
    await page.getByLabel('Description').fill('Second rule set')
    const rsEditor = page.getByLabel('Rule set matchers DSL')
    await rsEditor.click()
    await page.keyboard.type('domain:second-rs.example')
    await page.locator('header').getByRole('button', { name: 'Create rule set' }).click()
    await expect(page).toHaveURL(/\/console\/rule-sets\/nav-rs-b$/)
    await expect(page.locator('main')).toContainText('second-rs.example')

    const ruleSetsSubmenu = page.locator('#sidebar-group-rule-sets')
    await ruleSetsSubmenu.getByRole('link', { name: 'E2E Trackers' }).click()
    await expect(page).toHaveURL(/\/console\/rule-sets\/e2e-trackers$/)
    await expect(breadcrumb).toContainText('E2E Trackers')
    await expect(page.getByLabel('Description')).toHaveValue('Headless ad & tracker blocklist')
    await expect(page.getByLabel('Rule set matchers DSL')).toContainText('doubleclick.net')
    await expect(page.getByLabel('Rule set matchers DSL')).not.toContainText('second-rs.example')

    await ruleSetsSubmenu.getByRole('link', { name: 'Nav Rule Set B' }).click()
    await expect(page).toHaveURL(/\/console\/rule-sets\/nav-rs-b$/)
    await expect(breadcrumb).toContainText('Nav Rule Set B')
    await expect(page.getByLabel('Description')).toHaveValue('Second rule set')
    await expect(page.getByLabel('Rule set matchers DSL')).toContainText('second-rs.example')

    // 4. Edge nodes: Quick Jump directly between two standalone node detail pages
    await sidebar.getByRole('link', { name: 'Edge nodes & sync', exact: true }).click()
    await expect(page).toHaveURL(/\/console\/nodes$/)
    await page.locator('header').getByRole('button', { name: 'Add node' }).click()
    await expect(page).toHaveURL(/\/console\/nodes\/new$/)
    await page.getByLabel('Node ID').fill('edge-eu-1')
    await page.getByLabel('Region / proxy code').fill('eu')
    await page.getByLabel('Display label').fill('EU West')
    await page.getByLabel('Public host or IP').fill('203.0.113.43')
    await page.getByLabel('Reality SNI').fill('eu.example.com')
    await page.getByLabel('TLS SNI').fill('hy2-eu.example.com')
    await page.locator('header').getByRole('button', { name: 'Add node' }).click()
    await expect(page).toHaveURL(/\/console\/nodes\/edge-eu-1$/)
    await expect(page.getByRole('alert')).toContainText('Added node `EU West`.')
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await expect(breadcrumb).toContainText('EU West')
    await expect(page.getByLabel('Display label')).toHaveValue('EU West')

    await page.keyboard.press('Control+k')
    const cmdDialog = page.getByRole('dialog', { name: 'Command palette' })
    await expect(cmdDialog).toBeVisible()
    await cmdDialog.getByRole('textbox', { name: 'Search commands' }).fill('US East')
    await cmdDialog.getByRole('button', { name: /US East/ }).click()
    await expect(page).toHaveURL(/\/console\/nodes\/edge-us-1$/)
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await expect(breadcrumb).toContainText('US East')
    await expect(page.getByLabel('Display label')).toHaveValue('US East')

    expect(runtimeErrors).toEqual([])
  })

  test('inline garde validation, live revalidation, and server field-error hydration', async ({
    page,
  }) => {
    const runtimeErrors: string[] = []
    page.on('pageerror', (err) => {
      runtimeErrors.push(`pageerror: ${err.message}`)
    })

    await page.goto('/console')
    await page.getByLabel('Password').fill('dev-password')
    await page.getByRole('button', { name: 'Sign in' }).click()
    await expect(page.getByRole('navigation', { name: 'Breadcrumb' })).toContainText('Overview')

    // 1. NodeNewPage: empty submit marks required fields invalid inline, then live-clears on fix
    await page.getByRole('link', { name: 'Edge nodes & sync', exact: true }).click()
    await page.locator('header').getByRole('button', { name: 'Add node' }).click()
    await expect(page).toHaveURL(/\/console\/nodes\/new$/)
    await expect(page.getByRole('dialog')).toHaveCount(0)

    await page.locator('header').getByRole('button', { name: 'Add node' }).click()
    const nodeIdInput = page.getByLabel('Node ID')
    await expect(nodeIdInput).toHaveAttribute('aria-invalid', 'true')
    await expect(nodeIdInput).toHaveAttribute('aria-describedby', /-message/)
    await expect(page.getByLabel('Region / proxy code')).toHaveAttribute('aria-invalid', 'true')

    // Invalid port `0` triggers inline range validation; valid port clears it
    const xrayPort = page.getByLabel('TCP port')
    await xrayPort.fill('0')
    await expect(xrayPort).toHaveAttribute('aria-invalid', 'true')
    await xrayPort.fill('443')
    await expect(xrayPort).not.toHaveAttribute('aria-invalid', 'true')

    // Submitting a duplicate node ID hydrates the server 409 conflict inline onto `Node ID`
    await nodeIdInput.fill('edge-us-1')
    await page.getByLabel('Region / proxy code').fill('us')
    await page.getByLabel('Display label').fill('Duplicate US')
    await page.getByLabel('Public host or IP').fill('203.0.113.99')
    await page.getByLabel('Reality SNI').fill('dup.example.com')
    await page.getByLabel('TLS SNI').fill('hy2-dup.example.com')
    await page.locator('header').getByRole('button', { name: 'Add node' }).click()

    await expect(nodeIdInput).toHaveAttribute('aria-invalid', 'true')
    await expect(page.locator('main')).toContainText('duplicate node id `edge-us-1`')

    // Editing Node ID clears the server error immediately; cancel & discard changes
    await nodeIdInput.fill('edge-us-fresh')
    await expect(nodeIdInput).not.toHaveAttribute('aria-invalid', 'true')
    await page.locator('header').getByRole('button', { name: 'Cancel' }).click()
    await page.getByRole('button', { name: 'Discard & leave' }).click()
    await expect(page).toHaveURL(/\/console\/nodes$/)

    // 2. DeviceWorkspace: invalid characters block advancing from General -> Nodes
    await page.getByRole('link', { name: 'Devices', exact: true }).click()
    await page.locator('header').getByRole('button', { name: 'Add device' }).click()
    await expect(page).toHaveURL(/\/console\/devices\/new$/)
    const deviceName = page.getByLabel('Device name')
    await deviceName.fill('invalid name!')
    await page.getByRole('button', { name: 'Next: Nodes' }).click()

    await expect(deviceName).toHaveAttribute('aria-invalid', 'true')
    await expect(page.getByText(/use only letters, digits/)).toBeVisible()

    // Fixing the name clears the error and allows advancing to Nodes
    await deviceName.fill('valid-device-1')
    await expect(deviceName).not.toHaveAttribute('aria-invalid', 'true')
    await page.getByRole('button', { name: 'Next: Nodes' }).click()
    await expect(page.getByRole('heading', { name: 'Edge nodes' })).toBeVisible()

    expect(runtimeErrors).toEqual([])
  })
})
