import { useEffect, useRef, useState } from 'react';
import { downloadStarterDictionary, loadDictionaryCatalog, type StarterDictionaryEntry } from '@/client/dictionaryCatalog';
import { humanizeError } from '@/client/humanizeError';
import { QuireError } from '@/client/types';
import { useI18n } from '@/i18n';
import { useStudioShallow, useStudioStoreApi } from '@/state/studioStore';
import { useSingleFlightDryRun } from '@/ui';

/** Only mounted inside the two lazy dictionary surfaces. Installed packs work without the catalog. */
export function useDictionaries() {
  const { t } = useI18n();
  const store = useStudioStoreApi();
  const { installed, refresh, projectGen, runtime } = useStudioShallow((s) => ({
    installed: s.dictionaries,
    refresh: s.refreshDictionaries,
    projectGen: s.projectGen,
    runtime: s.runtime && !s.openingProject ? s.runtime.mode : null,
  }));
  const mode = runtime === 'local_native' ? 'native' : 'wasm';
  const { run, data: catalog, error: offline } = useSingleFlightDryRun({
    generation: projectGen, execute: () => loadDictionaryCatalog(mode),
  });
  const { run: read, error: readError, pending: reading } = useSingleFlightDryRun({
    generation: projectGen, execute: refresh,
  });
  const [pending, setPending] = useState<string | null>(null);
  const [failure, setFailure] = useState<{ key: string; message: string } | null>(null);
  const reqSeqRef = useRef(0);
  const busy = useRef(false);
  useEffect(() => {
    if (!runtime) return;
    run(undefined);
    read(undefined);
    return () => { reqSeqRef.current += 1; };
  }, [runtime, projectGen, read, run]);

  async function perform<T>(key: string, work: (current: () => boolean) => Promise<T | null>) {
    if (!runtime || busy.current) return null;
    const seq = ++reqSeqRef.current;
    const current = () => seq === reqSeqRef.current && store.getState().projectGen === projectGen;
    busy.current = true;
    setPending(key);
    setFailure(null);
    try {
      const result = await work(current);
      return current() ? result : null;
    } catch (err) {
      const code = err instanceof QuireError ? err.code : null;
      if (current()) {
        const message =
          code === 'dictionary_checksum'
            ? t('dict.checksumError')
            : code === 'network_error'
              ? t('dict.offline')
              : code === 'invalid_input'
                ? humanizeError(err, t).message
                : t('dict.writeError');
        setFailure({ key, message });
      }
      return null;
    } finally {
      busy.current = false;
      setPending(null);
    }
  }

  function download(entry: StarterDictionaryEntry) {
    return perform(entry.id, async (current) => {
      const bytes = await downloadStarterDictionary(mode, entry);
      if (!current()) return null;
      const { id, language, name, source, license } = entry;
      return store.getState().installDictionaryArchive({ bytes, id, language, name, source, license });
    });
  }
  return {
    installed, catalog, offline: !!offline, pending, failure, perform, download,
    retry: () => {
      if (offline) run(undefined);
      if (readError) read(undefined);
    },
    reading: !runtime || reading, readError: readError ? t('dict.readError') : null,
  };
}
