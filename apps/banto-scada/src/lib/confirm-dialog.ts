/**
 * 確認の窓を出し、答えを待つ。
 *
 * デスクトップ版では、Tauri の dialog プラグインが `window.confirm` を `async` の
 * 関数に差し替える。戻り値は Promise で、そのまま真偽値として読むと、答える前から
 * 常に真になり、確認が素通りする。ブラウザでは同期の真偽値が返る。どちらでも、
 * 「はい」のときだけ `true` を返す。
 */
export async function confirmDialog(message: string): Promise<boolean> {
  const answer: boolean | Promise<boolean> = window.confirm(message);
  return (await answer) === true;
}
