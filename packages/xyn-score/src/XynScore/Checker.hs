{-# LANGUAGE LambdaCase #-}

module XynScore.Checker
  ( CheckError (..)
  , CheckedTrack (..)
  , CheckedProgram (..)
  , checkProgram
  , formatCheckErrors
  ) where

import Control.Monad (forM_, unless, when)
import Control.Monad.Writer.Strict (Writer, execWriter, tell)
import qualified Data.List.NonEmpty as NE
import Data.Map.Strict (Map)
import qualified Data.Map.Strict as Map
import Data.Set (Set)
import qualified Data.Set as Set
import Data.Text (Text)
import qualified Data.Text as T
import XynScore.AST
import XynScore.Pretty (prettyDur, prettyPitch, prettySrcLoc)

-- | Semantic validation error with source location.
data CheckError = CheckError
  { errLoc :: !SrcLoc
  , errMsg :: !Text
  } deriving (Show, Eq, Ord)

-- | Validated track ready for evaluation.
data CheckedTrack = CheckedTrack
  { ctName    :: !Text
  , ctChannel :: !Int
  , ctProgram :: !(Maybe Int)
  , ctBody    :: !(Expr ())
  } deriving (Show, Eq)

-- | Validated program ready for evaluation.
data CheckedProgram = CheckedProgram
  { cpTempo    :: !Int
  , cpPatterns :: !(Map Text (Expr ()))
  , cpTracks   :: ![CheckedTrack]
  } deriving (Show, Eq)

type CheckM = Writer [CheckError]

emitErr :: SrcLoc -> Text -> CheckM ()
emitErr loc msg = tell [CheckError loc msg]

-- | Format check errors with @file:line:col@ prefixes.
formatCheckErrors :: [CheckError] -> Text
formatCheckErrors =
  T.intercalate "\n" . map (\e -> prettySrcLoc (errLoc e) <> ": error: " <> errMsg e)

-- | Validate an AST produced by 'XynScore.Parser.parseProgram'.
checkProgram :: Program SrcLoc -> Either [CheckError] CheckedProgram
checkProgram (Program decls) =
  let (tempos, patPairs, tracks) = collectDecls decls
      (patMap, dupErrs) = buildPatternMap patPairs
      errs = execWriter $ do
        tell dupErrs
        checkTempos tempos
        when (null tracks) $
          emitErr (defaultLoc decls) "program must contain at least one track declaration"
        forM_ patPairs $ \(_, _, body) -> checkExpr patMap body
        checkPatternCycles patMap patPairs
        forM_ tracks $ \(loc, td) -> checkTrack patMap loc td
  in if null errs
       then Right CheckedProgram
         { cpTempo    = case tempos of
                          [(_, bpm)] -> bpm
                          _          -> 120
         , cpPatterns = Map.map (fmap (const ())) patMap
         , cpTracks   = map (toCheckedTrack . snd) tracks
         }
       else Left errs

defaultLoc :: [Decl SrcLoc] -> SrcLoc
defaultLoc []    = SrcLoc "<input>" 1 1
defaultLoc (d:_) = SrcLoc (srcFile (declAnn d)) 1 1

collectDecls
  :: [Decl SrcLoc]
  -> ([(SrcLoc, Int)], [(SrcLoc, Text, Expr SrcLoc)], [(SrcLoc, TrackDef SrcLoc)])
collectDecls = foldr step ([], [], [])
  where
    step d (ts, ps, trs) = case d of
      DTempo loc bpm       -> ((loc, bpm) : ts, ps, trs)
      DPattern loc n body  -> (ts, (loc, n, body) : ps, trs)
      DTrack loc td        -> (ts, ps, (loc, td) : trs)

buildPatternMap :: [(SrcLoc, Text, Expr SrcLoc)] -> (Map Text (Expr SrcLoc), [CheckError])
buildPatternMap = foldl step (Map.empty, [])
  where
    step (m, errs) (loc, name, body)
      | Map.member name m =
          (m, errs ++ [CheckError loc ("duplicate pattern definition: @" <> name)])
      | otherwise =
          (Map.insert name body m, errs)

checkTempos :: [(SrcLoc, Int)] -> CheckM ()
checkTempos [] = pure ()
checkTempos ((loc, bpm) : rest) = do
  when (bpm <= 0) $
    emitErr loc ("tempo must be > 0 BPM, got " <> T.pack (show bpm))
  forM_ rest $ \(dupLoc, _) ->
    emitErr dupLoc "duplicate tempo declaration (at most one tempo is allowed)"

checkTrack :: Map Text (Expr SrcLoc) -> SrcLoc -> TrackDef SrcLoc -> CheckM ()
checkTrack patMap loc TrackDef{..} = do
  forM_ trackChannel $ \ch ->
    when (ch < 1 || ch > 16) $
      emitErr loc ("MIDI channel must be between 1 and 16, got " <> T.pack (show ch))
  forM_ trackProgram $ \prog ->
    when (prog < 0 || prog > 127) $
      emitErr loc ("MIDI program must be between 0 and 127, got " <> T.pack (show prog))
  checkExpr patMap trackBody

toCheckedTrack :: TrackDef SrcLoc -> CheckedTrack
toCheckedTrack TrackDef{..} = CheckedTrack
  { ctName    = trackName
  , ctChannel = maybe 1 id trackChannel
  , ctProgram = trackProgram
  , ctBody    = fmap (const ()) trackBody
  }

checkExpr :: Map Text (Expr SrcLoc) -> Expr SrcLoc -> CheckM ()
checkExpr patMap = \case
  ENote loc p dur -> do
    checkDur loc dur
    checkPitch loc p
  ERest loc dur ->
    checkDur loc dur
  EChord loc ps dur -> do
    checkDur loc dur
    forM_ (NE.toList ps) (checkPitch loc)
  ERef loc name ->
    unless (Map.member name patMap) $
      emitErr loc ("undefined pattern reference: @" <> name)
  ESeq _ xs ->
    forM_ xs (checkExpr patMap)
  EPar _ branches ->
    forM_ (NE.toList branches) (mapM_ (checkExpr patMap))
  ERepeat loc n body -> do
    when (n < 1) $
      emitErr loc ("repeat count must be >= 1, got " <> T.pack (show n))
    checkExpr patMap body
  ETranspose _ _ body ->
    checkExpr patMap body
  EReverse _ body ->
    checkExpr patMap body
  EEvery loc period _ body -> do
    when (period < 1) $
      emitErr loc ("every period must be >= 1, got " <> T.pack (show period))
    checkExpr patMap body
  EVelocity loc vel body -> do
    when (vel < 0 || vel > 127) $
      emitErr loc ("velocity must be between 0 and 127, got " <> T.pack (show vel))
    checkExpr patMap body

checkDur :: SrcLoc -> RawDur -> CheckM ()
checkDur loc d@(RawDur num den) = do
  when (den <= 0) $
    emitErr loc ("duration denominator must be > 0 in " <> prettyDur d)
  when (num <= 0) $
    emitErr loc ("duration numerator must be > 0 in " <> prettyDur d)

checkPitch :: SrcLoc -> Pitch -> CheckM ()
checkPitch loc p =
  let m = pitchToMidi p
  in when (m < 0 || m > 127) $
       emitErr loc
         ( "pitch " <> prettyPitch p <> " (MIDI " <> T.pack (show m)
             <> ") is outside valid MIDI range 0..127"
         )

collectRefs :: Expr SrcLoc -> [(SrcLoc, Text)]
collectRefs = \case
  ENote {}            -> []
  ERest {}            -> []
  EChord {}           -> []
  ERef loc name       -> [(loc, name)]
  ESeq _ xs           -> concatMap collectRefs xs
  EPar _ branches     -> concatMap (concatMap collectRefs) (NE.toList branches)
  ERepeat _ _ body    -> collectRefs body
  ETranspose _ _ body -> collectRefs body
  EReverse _ body     -> collectRefs body
  EEvery _ _ _ body   -> collectRefs body
  EVelocity _ _ body  -> collectRefs body

checkPatternCycles :: Map Text (Expr SrcLoc) -> [(SrcLoc, Text, Expr SrcLoc)] -> CheckM ()
checkPatternCycles patMap defs =
  let refGraph = Map.fromList [(name, collectRefs body) | (_, name, body) <- defs]
      go :: Set Text -> [Text] -> Text -> CheckM (Set Text)
      go done stack curr
        | Set.member curr done = pure done
        | otherwise = do
            let refs = Map.findWithDefault [] curr refGraph
            done' <- foldMCheck done refs
            pure (Set.insert curr done')
        where
          foldMCheck acc [] = pure acc
          foldMCheck acc ((refLoc, target) : rs)
            | target `elem` stack = do
                let cyc = target : reverse (takeWhile (/= target) stack) ++ [target]
                    msg = "cyclic pattern reference: " <> T.intercalate " -> " (map ("@" <>) cyc)
                emitErr refLoc msg
                foldMCheck acc rs
            | Map.member target patMap && not (Set.member target acc) = do
                acc' <- go acc (target : stack) target
                foldMCheck acc' rs
            | otherwise =
                foldMCheck acc rs
      foldTop _ [] = pure ()
      foldTop done ((_, name, _) : rest) = do
        done' <- go done [name] name
        foldTop done' rest
  in foldTop Set.empty defs
