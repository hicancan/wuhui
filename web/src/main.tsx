import { createRoot } from 'react-dom/client';
import './tokens.css';
import './styles.css';
import { App } from './App';
createRoot(document.getElementById('root')!).render(<App />);

if (import.meta.env.PROD && 'serviceWorker' in navigator) {
  navigator.serviceWorker.register('/sw.js', { updateViaCache: 'none' }).catch(console.warn);
}
