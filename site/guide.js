// A copy button on every code block, and the page list folded on phones.
document.querySelectorAll('.doc pre').forEach((pre) => {
  const button = Object.assign(document.createElement('button'), { type: 'button', className: 'copy', textContent: 'Copy' });
  button.addEventListener('click', async () => {
    try {
      await navigator.clipboard.writeText(pre.querySelector('code').textContent.trimEnd());
      button.textContent = 'Copied';
    } catch {
      button.textContent = 'Select and copy';
    }
    setTimeout(() => { button.textContent = 'Copy'; }, 1600);
  });
  pre.append(button);
});
const pages = document.querySelector('.guide details');
const wide = matchMedia('(min-width: 821px)');
const fold = () => { pages.open = wide.matches; };
wide.addEventListener('change', fold);
fold();
