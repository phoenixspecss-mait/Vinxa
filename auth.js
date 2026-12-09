const sdk = 'https://www.gstatic.com/firebasejs/11.10.0';
let connection;
let activeAuth;

export function initialize(apiKey, authDomain, projectId) {
  if (!connection) {
    connection = Promise.all([
      import(sdk + '/firebase-app.js'),
      import(sdk + '/firebase-auth.js'),
    ]).then(async ([app, methods]) => {
      activeAuth = methods.getAuth(app.initializeApp({ apiKey, authDomain, projectId }));
      await activeAuth.authStateReady();
      return { auth: activeAuth, methods };
    });
  }
  return connection.then(() => undefined);
}

export function currentUserId() {
  return activeAuth?.currentUser?.uid ?? '';
}

export async function observeAccount(onChange) {
  const { auth, methods } = await connection;
  return methods.onAuthStateChanged(auth, (user) => {
    onChange(user?.uid ?? '', user?.displayName || user?.email || '');
  });
}

export async function idToken(expectedUser) {
  const { auth } = await connection;
  const user = auth.currentUser;
  if (!user || (expectedUser && user.uid !== expectedUser)) throw new Error('Sign in to continue.');
  return user.getIdToken();
}

export async function signIn(mode, email, password) {
  const { auth, methods } = await connection;
  if (mode === 'google') {
    await methods.signInWithPopup(auth, new methods.GoogleAuthProvider());
  } else if (mode === 'create') {
    await methods.createUserWithEmailAndPassword(auth, email, password);
  } else if (mode === 'reset') {
    await methods.sendPasswordResetEmail(auth, email);
  } else {
    await methods.signInWithEmailAndPassword(auth, email, password);
  }
}

export async function signOut() {
  const { auth, methods } = await connection;
  await methods.signOut(auth);
}
