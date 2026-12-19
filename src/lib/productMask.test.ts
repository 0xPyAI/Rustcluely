import { describe, expect, it } from 'vitest';
import { maskProductAttributes, restoreProductAttributes } from './productMask';

describe('productMask', () => {
  it('masks product names in accessible attributes and restores the originals', () => {
    document.body.innerHTML =
      '<img alt="Rustcluely" src="x.svg"><button title="Hide Rustcluely (Ctrl+Shift+V)" aria-label="Ask 0xPyAI">Rustcluely</button>';
    const image = document.querySelector('img')!;
    const button = document.querySelector('button')!;

    maskProductAttributes(document);
    expect(image.getAttribute('alt')).toBe('Assistant');
    expect(button.getAttribute('title')).toBe('Hide Assistant (Ctrl+Shift+V)');
    expect(button.getAttribute('aria-label')).toBe('Ask Assistant');
    expect(button.textContent).toBe('Rustcluely');

    restoreProductAttributes(document);
    expect(image.getAttribute('alt')).toBe('Rustcluely');
    expect(button.getAttribute('title')).toBe('Hide Rustcluely (Ctrl+Shift+V)');
    expect(button.getAttribute('aria-label')).toBe('Ask 0xPyAI');
  });
});
