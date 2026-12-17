// The local application has no release feed or public key. Only a publisher
// providing both keys and a repository can opt the binary into signed updates.
export function updateConfig(env) {
  const pubkey = env.TAURI_SIGNING_PUBLIC_KEY?.trim();
  const privateKey = env.TAURI_SIGNING_PRIVATE_KEY?.trim();
  const repo = env.RUSTCLUELY_REPOSITORY?.trim();
  if (repo && !/^[a-zA-Z0-9-]+\/(?!\.{1,2}$)[a-zA-Z0-9_.-]+$/.test(repo)) {
    throw new Error('RUSTCLUELY_REPOSITORY must be a GitHub owner/repository pair.');
  }
  if (!pubkey && !privateKey) return null;
  if (!pubkey || !privateKey || !repo) {
    throw new Error('Signed builds need both Tauri signing keys and RUSTCLUELY_REPOSITORY.');
  }
  return {
    bundle: { createUpdaterArtifacts: true, homepage: 'https://github.com/' + repo },
    plugins: {
      updater: {
        pubkey,
        endpoints: ['https://github.com/' + repo + '/releases/latest/download/latest.json'],
        requireSignedVersion: true,
      },
    },
  };
}
