import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const rootDir = path.resolve(__dirname, '..');

// The same as CLASS_ID in src/widget/mod.rs.
const widgetClassId = 'AE4A6268-837A-40B9-8D79-82D8B69F0A56';

// The name that Windows shows: in the Start menu, the startup apps and the Widgets board. The name of
// the package itself has to stay the one that is reserved in the Store.
const appName = 'Performance';

function parseArgs(argv) {
  const opts = {
    skipBuild: false,
    skipUploadBundle: false,
    exePath: '',
    identityName: process.env.MS_STORE_IDENTITY_NAME?.trim() || 'KabronKline.WinPerfWidget',
    publisher:
      process.env.MS_STORE_PUBLISHER?.trim() ||
      'CN=2C067164-5F88-4758-90C3-1681DB9B1A67',
    publisherDisplayName:
      process.env.MS_STORE_PUBLISHER_DISPLAY_NAME?.trim() || 'Kabron Kline',
  };

  for (const arg of argv) {
    if (arg === '--skip-build' || arg === '--skip-native') opts.skipBuild = true;
    else if (arg === '--skip-upload-bundle') opts.skipUploadBundle = true;
    else if (arg.startsWith('--exe=')) opts.exePath = arg.slice('--exe='.length).trim();
    else if (arg.startsWith('--identity-name='))
      opts.identityName = arg.slice('--identity-name='.length).trim();
    else if (arg.startsWith('--publisher='))
      opts.publisher = arg.slice('--publisher='.length).trim();
    else if (arg.startsWith('--publisher-display-name='))
      opts.publisherDisplayName = arg.slice('--publisher-display-name='.length).trim();
    else {
      throw new Error(`Unknown flag: ${arg}`);
    }
  }

  return opts;
}

function readCargoVersion() {
  const cargoToml = fs.readFileSync(path.join(rootDir, 'Cargo.toml'), 'utf8');
  const m = cargoToml.match(/^version\s*=\s*"([^"]+)"/m);
  if (!m) throw new Error('Unable to parse package version from Cargo.toml');
  return m[1].split(/[-+]/)[0];
}

function runCommand(cmd, args, cwd) {
  const res = spawnSync(cmd, args, {
    cwd,
    env: process.env,
    stdio: 'inherit',
    shell: false,
  });
  if (res.error) throw res.error;
  if (res.status !== 0) {
    throw new Error(`Command failed (${res.status}): ${cmd} ${args.join(' ')}`);
  }
}

function findMakeAppx() {
  const base = 'C:\\Program Files (x86)\\Windows Kits\\10\\bin';
  if (!fs.existsSync(base)) {
    throw new Error('Windows Kits 10 bin directory not found.');
  }
  const versions = fs
    .readdirSync(base)
    .filter((d) => /^\d+\./.test(d))
    .sort((a, b) => a.localeCompare(b, undefined, { numeric: true }))
    .reverse();

  for (const v of versions) {
    const candidate = path.join(base, v, 'x64', 'makeappx.exe');
    if (fs.existsSync(candidate)) return candidate;
  }
  throw new Error('makeappx.exe not found under Windows Kits 10.');
}

function escapeRegex(value) {
  return value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

function escapeXmlText(value) {
  return value
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&apos;');
}

// Lets the Widgets board start winperfwidget-widget.exe and offer its widget.
function renderWidgetExtensions() {
  const sizes = ['small', 'medium', 'large']
    .map((size) => `<Capability><Size Name="${size}" /></Capability>`)
    .join('\n                      ');
  const screenshot = (theme) =>
    `<Screenshots><Screenshot Path="assets\\WidgetScreenshot${theme}.png" DisplayAltText="CPU, memory, GPU and network charts" /></Screenshots>`;
  return `<com:Extension Category="windows.comServer">
          <com:ComServer>
            <com:ExeServer Executable="app\\winperfwidget-widget.exe" DisplayName="${appName}">
              <com:Class Id="${widgetClassId}" DisplayName="${appName}" />
            </com:ExeServer>
          </com:ComServer>
        </com:Extension>
        <uap3:Extension Category="windows.appExtension">
          <uap3:AppExtension Name="com.microsoft.windows.widgets" Id="WinPerfWidget" DisplayName="${appName}" PublicFolder="Public">
            <uap3:Properties>
              <WidgetProvider>
                <ProviderIcons><Icon Path="assets\\Square44x44Logo.png" /></ProviderIcons>
                <Activation><CreateInstance ClassId="${widgetClassId}" /></Activation>
                <Definitions>
                  <Definition Id="SystemPerformance" DisplayName="${appName}" Description="Live CPU, memory, GPU and network charts. The large size also lists the busiest processes." AllowMultiple="false">
                    <Capabilities>
                      ${sizes}
                    </Capabilities>
                    <ThemeResources>
                      <Icons><Icon Path="assets\\Square44x44Logo.png" /></Icons>
                      ${screenshot('Light')}
                      <DarkMode>${screenshot('Dark')}</DarkMode>
                    </ThemeResources>
                  </Definition>
                </Definitions>
              </WidgetProvider>
            </uap3:Properties>
          </uap3:AppExtension>
        </uap3:Extension>`;
}

function renderAppxManifest(opts) {
  const templatePath = path.join(rootDir, 'msix', 'appxmanifest.xml');
  const raw = fs.readFileSync(templatePath, 'utf8');

  const vars = {
    identityName: escapeXmlText(opts.identityName),
    arch: 'x64',
    publisher: escapeXmlText(opts.publisher),
    version: `${opts.version}.0`,
    displayName: escapeXmlText(opts.displayName),
    appName,
    publisherDisplayName: escapeXmlText(opts.publisherDisplayName),
    description: escapeXmlText(
      'Ultra-lightweight pure native Rust Windows 11 taskbar performance widget and historical telemetry studio.',
    ),
    logo: 'assets\\StoreLogo.png',
    resourceLanguages: '<Resource Language="en-US" />',
    minVersion: '10.0.17763.0',
    maxVersionTested: '10.0.26100.0',
    capabilities: '<Capabilities><rescap:Capability Name="runFullTrust" /></Capabilities>',
    applicationId: 'WinPerfWidget',
    executable: 'app\\winperfwidget.exe',
    backgroundColor: 'transparent',
    square150x150Logo: 'assets\\Square150x150Logo.png',
    square44x44Logo: 'assets\\Square44x44Logo.png',
    defaultTile: `<uap:DefaultTile Wide310x150Logo="assets\\Wide310x150Logo.png" Square71x71Logo="assets\\SmallTile.png" Square310x310Logo="assets\\LargeTile.png" />`,
    splashScreen: `<uap:SplashScreen Image="assets\\SplashScreen.png" />`,
    extensions: `<Extensions>
        <uap3:Extension Category="windows.protocol">
          <uap3:Protocol Name="winperfwidget" Parameters="&quot;%1&quot;">
            <uap:DisplayName>${appName}</uap:DisplayName>
          </uap3:Protocol>
        </uap3:Extension>
        <desktop:Extension Category="windows.startupTask" Executable="app\\winperfwidget.exe" EntryPoint="Windows.FullTrustApplication" uap10:Parameters="--background">
          <desktop:StartupTask TaskId="WinPerfWidgetStartup" Enabled="false" DisplayName="${appName}" />
        </desktop:Extension>
        ${renderWidgetExtensions()}
      </Extensions>`,
  };

  let out = raw;
  for (const [k, v] of Object.entries(vars)) {
    out = out.replaceAll(`\${${k}}`, v);
  }
  return out;
}

function verifyMsixArchive(msixPath, expected) {
  const psScript = [
    '$ErrorActionPreference = "Stop"',
    'Add-Type -AssemblyName System.IO.Compression.FileSystem',
    '$zip = [System.IO.Compression.ZipFile]::OpenRead($env:VERIFY_MSIX_PATH)',
    'try {',
    '  $entries = @($zip.Entries | ForEach-Object { $_.FullName -replace "\\\\", "/" })',
    '  $manifestEntry = $zip.GetEntry("AppxManifest.xml")',
    '  if (-not $manifestEntry) { throw "Missing AppxManifest.xml inside MSIX" }',
    '  $reader = New-Object System.IO.StreamReader($manifestEntry.Open())',
    '  $manifestXml = $reader.ReadToEnd()',
    '  $reader.Dispose()',
    '  $out = [PSCustomObject]@{ entries = $entries; manifest = $manifestXml }',
    '  $out | ConvertTo-Json -Depth 4 -Compress',
    '} finally {',
    '  $zip.Dispose()',
    '}',
  ].join('\n');

  const res = spawnSync('powershell', ['-NoProfile', '-NonInteractive', '-Command', psScript], {
    env: { ...process.env, VERIFY_MSIX_PATH: msixPath },
    encoding: 'utf8',
    maxBuffer: 16 * 1024 * 1024,
  });

  if (res.error) throw res.error;
  if (res.status !== 0) {
    throw new Error(`Failed to inspect MSIX archive: ${res.stderr || res.stdout}`);
  }

  const parsed = JSON.parse(res.stdout);
  const entrySet = new Set(parsed.entries);
  const manifest = parsed.manifest;

  const requiredEntries = [
    'AppxManifest.xml',
    'app/winperfwidget.exe',
    'app/winperfwidget-ui.exe',
    'app/winperfwidget-widget.exe',
    'assets/StoreLogo.png',
    'assets/Square44x44Logo.png',
    'assets/Square150x150Logo.png',
    'assets/Wide310x150Logo.png',
    'assets/SmallTile.png',
    'assets/LargeTile.png',
    'assets/BadgeLogo.png',
    'assets/SplashScreen.png',
    'assets/WidgetScreenshotLight.png',
    'assets/WidgetScreenshotDark.png',
  ];

  const missingEntries = requiredEntries.filter((entry) => !entrySet.has(entry));
  if (missingEntries.length > 0) {
    throw new Error(`MSIX archive is missing required entries:\n  - ${missingEntries.join('\n  - ')}`);
  }

  const manifestChecks = [
    { label: 'IgnorableNamespaces', pattern: /IgnorableNamespaces="uap uap3 uap10 com desktop rescap"/ },
    { label: 'runFullTrust capability', pattern: /Name="runFullTrust"/ },
    {
      label: 'winperfwidget protocol',
      pattern: /<uap3:Protocol\s+Name="winperfwidget"\s+Parameters="[^"]*%1[^"]*"/,
    },
    { label: 'MinVersion="10.0.17763.0"', pattern: /MinVersion="10\.0\.17763\.0"/ },
    { label: 'MaxVersionTested="10.0.26100.0"', pattern: /MaxVersionTested="10\.0\.26100\.0"/ },
    {
      label: 'desktop:StartupTask with --background',
      pattern:
        /<desktop:Extension[^>]*uap10:Parameters="--background"[\s\S]*?<desktop:StartupTask[^>]*TaskId="WinPerfWidgetStartup"/,
    },
    {
      label: 'widget provider and the COM class that it names',
      pattern: new RegExp(
        `<com:Class\\s+Id="${widgetClassId}"[\\s\\S]*"com\\.microsoft\\.windows\\.widgets"[\\s\\S]*<CreateInstance\\s+ClassId="${widgetClassId}"`,
      ),
    },
    { label: 'Windows App Runtime dependency', pattern: /<PackageDependency\s+Name="Microsoft\.WindowsAppRuntime\.2"/ },
    {
      label: `Identity Name="${expected.identityName}"`,
      pattern: new RegExp(`<Identity[^>]*Name="${escapeRegex(expected.identityName)}"`),
    },
    {
      label: `Identity Publisher="${expected.publisher}"`,
      pattern: new RegExp(`<Identity[^>]*Publisher="${escapeRegex(expected.publisher)}"`),
    },
    {
      label: 'Identity Version 4th segment is 0',
      pattern: /<Identity[^>]*Version="\d+\.\d+\.\d+\.0"/,
    },
    {
      label: `<DisplayName>${expected.displayName}</DisplayName>`,
      pattern: new RegExp(`<DisplayName>${escapeRegex(escapeXmlText(expected.displayName))}</DisplayName>`),
    },
    {
      label: `the name "${appName}" for the app and its widget`,
      pattern: new RegExp(`<uap:VisualElements[^>]*DisplayName="${appName}"[\\s\\S]*<Definition[^>]*DisplayName="${appName}"`),
    },
    {
      label: `<PublisherDisplayName>${expected.publisherDisplayName}</PublisherDisplayName>`,
      pattern: new RegExp(
        `<PublisherDisplayName>${escapeRegex(escapeXmlText(expected.publisherDisplayName))}</PublisherDisplayName>`,
      ),
    },
  ];

  const failedManifestChecks = manifestChecks.filter((c) => !c.pattern.test(manifest));
  if (failedManifestChecks.length > 0) {
    throw new Error(
      `AppxManifest.xml failed validation checks:\n  - ${failedManifestChecks.map((c) => c.label).join('\n  - ')}`,
    );
  }

  const identityMatch = manifest.match(/<Identity\s+([^>]+)\/>/);
  return {
    entryCount: parsed.entries.length,
    identityLine: identityMatch ? identityMatch[0] : '',
  };
}

function createMsixUploadArchive(msixPath, uploadPath) {
  const psScript = [
    '$ErrorActionPreference = "Stop"',
    'Add-Type -AssemblyName System.IO.Compression',
    'Add-Type -AssemblyName System.IO.Compression.FileSystem',
    'if (Test-Path -LiteralPath $env:UPLOAD_PATH) { Remove-Item -LiteralPath $env:UPLOAD_PATH -Force }',
    '$zip = [System.IO.Compression.ZipFile]::Open($env:UPLOAD_PATH, [System.IO.Compression.ZipArchiveMode]::Create)',
    'try {',
    '  $entryName = [System.IO.Path]::GetFileName($env:SOURCE_MSIX)',
    '  [System.IO.Compression.ZipFileExtensions]::CreateEntryFromFile($zip, $env:SOURCE_MSIX, $entryName, [System.IO.Compression.CompressionLevel]::Optimal) | Out-Null',
    '} finally {',
    '  $zip.Dispose()',
    '}',
  ].join('\n');

  const res = spawnSync('powershell', ['-NoProfile', '-NonInteractive', '-Command', psScript], {
    env: { ...process.env, SOURCE_MSIX: msixPath, UPLOAD_PATH: uploadPath },
    encoding: 'utf8',
  });

  if (res.error) throw res.error;
  if (res.status !== 0) {
    throw new Error(`Failed to create .msixupload archive: ${res.stderr || res.stdout}`);
  }
}

function main() {
  if (process.platform !== 'win32') {
    throw new Error('Microsoft Store MSIX packaging requires Windows 10/11.');
  }

  const opts = parseArgs(process.argv.slice(2));
  const version = readCargoVersion();
  const displayName = 'WinPerfWidget';

  if (!opts.skipBuild) {
    console.log('Building Pure Rust Windows winperfwidget.exe (daemon), winperfwidget-widget.exe and winperfwidget-ui.exe...');
    runCommand(
      'cargo',
      [
        'build', '--release', '--target', 'x86_64-pc-windows-msvc', '--no-default-features',
        '--bin', 'winperfwidget', '--bin', 'winperfwidget-widget',
      ],
      rootDir,
    );
    runCommand(
      'cargo',
      ['build', '--release', '--target', 'x86_64-pc-windows-msvc', '--features', 'ui', '--bin', 'winperfwidget-ui'],
      rootDir,
    );
  }

  const exeCandidates = opts.exePath
    ? [opts.exePath]
    : [
        path.join(rootDir, 'target', 'x86_64-pc-windows-msvc', 'release', 'winperfwidget.exe'),
        path.join(rootDir, 'target', 'release', 'winperfwidget.exe'),
      ];
  const exePath = exeCandidates.find((p) => fs.existsSync(p));
  if (!exePath) {
    throw new Error(`winperfwidget.exe not found. Checked:\n  - ${exeCandidates.join('\n  - ')}`);
  }
  const otherExePaths = ['winperfwidget-ui.exe', 'winperfwidget-widget.exe'].map((name) =>
    path.join(path.dirname(exePath), name),
  );
  for (const p of otherExePaths) {
    if (!fs.existsSync(p)) throw new Error(`${path.basename(p)} not found alongside daemon at: ${p}`);
  }

  const stageDir = path.join(rootDir, 'release', 'msix-stage');
  const stageAppDir = path.join(stageDir, 'app');
  const stageAssetsDir = path.join(stageDir, 'assets');
  fs.rmSync(stageDir, { recursive: true, force: true });
  fs.mkdirSync(stageAppDir, { recursive: true });
  fs.mkdirSync(stageAssetsDir, { recursive: true });

  fs.copyFileSync(exePath, path.join(stageAppDir, 'winperfwidget.exe'));
  for (const p of otherExePaths) {
    fs.copyFileSync(p, path.join(stageAppDir, path.basename(p)));
  }

  const appxAssetsSrc = path.join(rootDir, 'build-resources', 'appx');
  if (!fs.existsSync(appxAssetsSrc)) {
    console.log('Generating MSIX Store visual assets...');
    runCommand(process.execPath, [path.join(__dirname, 'generate-icons.mjs')], rootDir);
  }
  for (const dir of [appxAssetsSrc, path.join(rootDir, 'msix')]) {
    for (const file of fs.readdirSync(dir)) {
      if (file.toLowerCase().endsWith('.png')) {
        fs.copyFileSync(path.join(dir, file), path.join(stageAssetsDir, file));
      }
    }
  }

  const manifestXml = renderAppxManifest({
    identityName: opts.identityName,
    publisher: opts.publisher,
    version,
    displayName,
    publisherDisplayName: opts.publisherDisplayName,
  });
  fs.writeFileSync(path.join(stageDir, 'AppxManifest.xml'), manifestXml, 'utf8');

  const releaseDir = path.join(rootDir, 'release');
  fs.mkdirSync(releaseDir, { recursive: true });
  const msixPath = path.join(releaseDir, `WinPerfWidget-${version}-win-x64.msix`);
  if (fs.existsSync(msixPath)) fs.unlinkSync(msixPath);

  const makeappx = findMakeAppx();
  console.log(`Packaging MSIX via makeappx.exe (Identity=${opts.identityName})...`);
  runCommand(makeappx, ['pack', '/d', stageDir, '/p', msixPath, '/o'], rootDir);

  if (!fs.existsSync(msixPath)) {
    throw new Error(`Expected MSIX output not found at: ${msixPath}`);
  }

  console.log('Verifying MSIX archive contents and AppxManifest.xml...');
  const verification = verifyMsixArchive(msixPath, {
    identityName: opts.identityName,
    publisher: opts.publisher,
    displayName,
    publisherDisplayName: opts.publisherDisplayName,
  });
  const msixSizeMb = (fs.statSync(msixPath).size / (1024 * 1024)).toFixed(2);

  let uploadPath = '';
  let uploadSizeMb = '';
  if (!opts.skipUploadBundle) {
    uploadPath = path.join(releaseDir, `WinPerfWidget-${version}-win-x64.msixupload`);
    console.log('Creating Partner Center .msixupload bundle...');
    createMsixUploadArchive(msixPath, uploadPath);
    uploadSizeMb = (fs.statSync(uploadPath).size / (1024 * 1024)).toFixed(2);
  }

  console.log('\nMSIX build & verification succeeded:');
  console.log(`  MSIX:       ${msixPath} (${msixSizeMb} MB, ${verification.entryCount} entries)`);
  if (uploadPath) {
    console.log(`  Store ZIP:  ${uploadPath} (${uploadSizeMb} MB)`);
  }
  console.log(`  Identity:   ${verification.identityLine}`);
}

main();
