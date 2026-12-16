import { createRoot } from 'react-dom/client';
import '@hicancan/linen-ui/style.css';
import './tokens.css';
import './styles.css';
import { App } from './App';
createRoot(document.getElementById('root')!).render(<App />);
