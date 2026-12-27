import { matchDictionaryForLanguage } from '@/client/dictionaryCatalog';
import type { AcceptedWordsReport, DictionaryInfo, QuireClient } from '@/client/types';
import type { RuntimeHelpers } from './runtimeHelpers';
import type { SliceSet, StoreGet, StoreInternals, StudioRuntime, StudioState } from './types';
import { retryRead } from './writeRecovery';

export function wordReviewLanguage(s: StudioState) {
  return s.volumeSettings?.layout?.language ?? s.structure?.language ??
    s.structure?.detected_language ?? s.volumeSettings?.language?.typeset;
}

export function createWordReviewSlice(
  set: SliceSet, get: StoreGet, rt: StudioRuntime, h: RuntimeHelpers, internals: StoreInternals,
) {
  let dictionarySeq = 0;
  let acceptedSeq = 0;
  let writing = false;
  const current = (client: QuireClient, gen: number) => !rt.disposed && get().client === client &&
    gen === get().projectGen && !get().openingProject;

  async function refreshDictionaries() {
    const { client, projectGen } = get();
    if (!client || !current(client, projectGen)) return false;
    const seq = ++dictionarySeq;
    const dictionaries = await client.listDictionaries();
    if (seq !== dictionarySeq || !current(client, projectGen)) return false;
    set({ dictionaries });
    return true;
  }

  async function libraryWrite<T>(write: (client: QuireClient) => Promise<T>, changed: (result: T) => DictionaryInfo | string) {
    const { client, projectGen } = get();
    if (!client || !current(client, projectGen) || writing) return null;
    writing = true;
    try {
      const result = await write(client);
      if (!current(client, projectGen)) return null;
      ++dictionarySeq;
      const entry = changed(result);
      const id = typeof entry === 'string' ? entry : entry.id;
      const dictionaries = get().dictionaries.filter((item) => item.id !== id);
      if (typeof entry !== 'string') dictionaries.push(entry);
      dictionaries.sort(
        (a, b) =>
          a.name.toLowerCase().localeCompare(b.name.toLowerCase()) || a.id.localeCompare(b.id),
      );
      // Removing the automatic language match must not silently activate a different region.
      const state = get();
      const selected = state.editTool.wordDictionaryId ??
        matchDictionaryForLanguage(wordReviewLanguage(state), state.dictionaries, []).installed?.id;
      if (typeof entry === 'string' && selected === id) {
        set({ dictionaries, editTool: { ...state.editTool, wordDictionaryId: '', wordGroupIndex: 0 } });
      } else {
        set({ dictionaries });
      }
      return result;
    } finally {
      writing = false;
    }
  }

  async function reconcileWordReviewVersion(observedVersion: number) {
    const { client, projectGen, structure } = get();
    const known = structure?.state_version;
    if (!client || known === undefined || observedVersion <= known || !current(client, projectGen)) return;
    // Omit `'review'` so layout-only edits that advanced `volumeSettings.state_version` ahead of
    // `structure.state_version` still refresh `structure` to match the live revision.
    await h.reconcileUnconfirmedWrite(client, projectGen, known);
  }

  async function refreshAcceptedWords() {
    const { client, projectGen, capabilities } = get();
    if (!client || !capabilities.can_edit_text || !current(client, projectGen)) return false;
    const seq = ++acceptedSeq;
    const live = () => current(client, projectGen) && seq === acceptedSeq;
    const acceptedWords = await retryRead(() => client.listAcceptedWords(), live);
    if (!live()) return false;
    const known = get().structure?.state_version;
    if (known !== undefined && acceptedWords.state_version > known) {
      await reconcileWordReviewVersion(acceptedWords.state_version);
      return false;
    }
    if (get().structure?.state_version !== acceptedWords.state_version) return false;
    set({ acceptedWords });
    return true;
  }

  function changeAcceptedWords(action: 'acceptWords' | 'removeAcceptedWords', words: string[], version: number) {
    const { projectGen, capabilities, structure } = get();
    if (!capabilities.can_edit_text || structure?.state_version !== version) return Promise.resolve(null);
    return h.runAction(async (client): Promise<AcceptedWordsReport | null> => {
      const result = await h.writeBook(client, () => client[action](words, version));
      if (!current(client, projectGen)) return null;
      // The edit owns a history step and a shelf save even if a different review is now visible.
      if (result.state_version !== version) await internals.refreshStructureAndSettings();
      if (!current(client, projectGen) || get().structure?.state_version !== result.state_version) return null;
      // Supersede any redundant `refreshAcceptedWords` spawned while `refreshStructureAndSettings`
      // advanced `structure.state_version` ahead of `acceptedWords`.
      ++acceptedSeq;
      set({ acceptedWords: result });
      return result;
    });
  }

  return {
    refreshDictionaries,
    installDictionaryArchive: (input: Parameters<QuireClient['installDictionaryArchive']>[0]) =>
      libraryWrite((client) => client.installDictionaryArchive(input), (result) => result.dictionary),
    installDictionaryPair: (input: Parameters<QuireClient['installDictionaryPair']>[0]) =>
      libraryWrite((client) => client.installDictionaryPair(input), (result) => result.dictionary),
    removeDictionary: (id: string) =>
      libraryWrite((client) => client.removeDictionary(id), (result) => result.id),
    refreshAcceptedWords,
    reconcileWordReviewVersion,
    acceptWords: (words: string[], version: number) => changeAcceptedWords('acceptWords', words, version),
    removeAcceptedWords: (words: string[], version: number) => changeAcceptedWords('removeAcceptedWords', words, version),
  };
}
