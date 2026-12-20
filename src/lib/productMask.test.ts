import { afterEach, describe, expect, it } from 'vitest';
import { maskProductAttributes, restoreProductAttributes, setProductMask } from './productMask';

afterEach(() => {
  setProductMask(false);
  document.body.innerHTML = '';
  document.documentElement.removeAttribute('aria-hidden');
});

describe('productMask', () => {
  it('masks product names in accessible attributes and text, then restores them', () => {
    document.body.innerHTML =
      '<img alt="Rustcluely" src="x.svg"><button title="Hide Rustcluely (Ctrl+Shift+V)" aria-label="Ask 0xPyAI">Welcome to Rustcluely</button>' +
      '<div class="prose-hud" data-preserve-text><p>Ask about Rustcluely code</p></div><textarea>Rustcluely</textarea>';
    const image = document.querySelector('img')!;
    const button = document.querySelector('button')!;
    const answer = document.querySelector('.prose-hud p')!;
    const input = document.querySelector('textarea')!;

    maskProductAttributes(document);
    expect(image.getAttribute('alt')).toBe('Assistant');
    expect(button.getAttribute('title')).toBe('Hide Assistant (Ctrl+Shift+V)');
    expect(button.getAttribute('aria-label')).toBe('Ask Assistant');
    expect(button.textContent).toBe('Welcome to Assistant');
    expect(answer.textContent).toBe('Ask about Rustcluely code');
    expect(input.textContent).toBe('Rustcluely');

    restoreProductAttributes(document);
    expect(image.getAttribute('alt')).toBe('Rustcluely');
    expect(button.getAttribute('title')).toBe('Hide Rustcluely (Ctrl+Shift+V)');
    expect(button.getAttribute('aria-label')).toBe('Ask 0xPyAI');
    expect(button.textContent).toBe('Welcome to Rustcluely');
  });

  it('hides the page from accessibility clients and restores it when disabled', () => {
    document.body.innerHTML = '<div id="app"><button>Snap</button></div>';
    setProductMask(true);
    expect(document.documentElement.getAttribute('aria-hidden')).toBe('true');
    expect(document.body.getAttribute('aria-hidden')).toBe('true');
    expect(document.getElementById('app')!.getAttribute('aria-hidden')).toBe('true');
    expect(document.querySelector('button')!.textContent).toBe('Snap');

    setProductMask(false);
    expect(document.documentElement.hasAttribute('aria-hidden')).toBe(false);
    expect(document.body.hasAttribute('aria-hidden')).toBe(false);
    expect(document.getElementById('app')!.hasAttribute('aria-hidden')).toBe(false);
  });

  it('masks dynamically added text and attributes while enabled', async () => {
    setProductMask(true);
    const button = document.createElement('button');
    button.title = 'Open Rustcluely on GitHub';
    button.textContent = 'Rustcluely';
    document.body.appendChild(button);
    await Promise.resolve();
    expect(button.getAttribute('title')).toBe('Open Assistant on GitHub');
    expect(button.textContent).toBe('Assistant');
    expect(button.getAttribute('aria-hidden')).toBe('true');
    setProductMask(false);
    expect(button.hasAttribute('aria-hidden')).toBe(false);
  });
});
