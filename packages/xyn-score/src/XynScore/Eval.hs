{-# LANGUAGE LambdaCase #-}

module XynScore.Eval
  ( NoteEvent (..)
  , TrackEvents (..)
  , ScoreEvents (..)
  , TrackTimeline (..)
  , EvalEnv (..)
  , defaultEvalEnv
  , evalProgram
  , evalExpr
  , transposeExpr
  , reverseExpr
  , exprDuration
  , formatEventsText
  ) where

import Data.List (sortBy)
import qualified Data.List.NonEmpty as NE
import Data.Map.Strict (Map)
import qualified Data.Map.Strict as Map
import Data.Ord (comparing)
import Data.Ratio (denominator, numerator, (%))
import Data.Text (Text)
import qualified Data.Text as T
import XynScore.AST
import XynScore.Checker (CheckedProgram (..), CheckedTrack (..))
import XynScore.Pretty (prettyPitch, prettyStringLit)

-- | A single evaluated musical note event.
data NoteEvent = NoteEvent
  { neStart    :: !Rational  -- ^ Start time in whole notes from track start.
  , neDuration :: !Rational  -- ^ Duration in whole notes.
  , nePitch    :: !Int       -- ^ MIDI note number (C4 = 60).
  , neVelocity :: !Int       -- ^ MIDI velocity (0..127).
  } deriving (Show, Eq, Ord)

-- | Evaluated timeline returned by 'evalExpr'.
data TrackTimeline = TrackTimeline
  { tlDuration :: !Rational
  , tlEvents   :: ![NoteEvent]
  } deriving (Show, Eq)

-- | Evaluated events for a single track.
data TrackEvents = TrackEvents
  { teName     :: !Text
  , teChannel  :: !Int
  , teProgram  :: !(Maybe Int)
  , teDuration :: !Rational
  , teEvents   :: ![NoteEvent]
  } deriving (Show, Eq)

-- | Complete evaluated score across all tracks.
data ScoreEvents = ScoreEvents
  { seTempo  :: !Int
  , seTracks :: ![TrackEvents]
  } deriving (Show, Eq)

-- | Evaluation environment carrying active pattern definitions and transforms.
data EvalEnv = EvalEnv
  { envPatterns  :: !(Map Text (Expr ()))
  , envTranspose :: !Int
  , envVelocity  :: !Int
  , envIter      :: !Int
  } deriving (Show, Eq)

-- | Construct an initial evaluation environment from a pattern map.
defaultEvalEnv :: Map Text (Expr ()) -> EvalEnv
defaultEvalEnv pats = EvalEnv
  { envPatterns  = pats
  , envTranspose = 0
  , envVelocity  = 96
  , envIter      = 1
  }

-- | Evaluate a validated program into timed event lists per track.
evalProgram :: CheckedProgram -> ScoreEvents
evalProgram CheckedProgram{..} =
  let env = defaultEvalEnv cpPatterns
  in ScoreEvents
       { seTempo  = cpTempo
       , seTracks = map (evalTrack env) cpTracks
       }

evalTrack :: EvalEnv -> CheckedTrack -> TrackEvents
evalTrack env CheckedTrack{..} =
  let tl = evalExpr env ctBody
  in TrackEvents
       { teName     = ctName
       , teChannel  = ctChannel
       , teProgram  = ctProgram
       , teDuration = tlDuration tl
       , teEvents   = tlEvents tl
       }

-- | Pure total evaluator from pattern expression to canonically sorted timeline.
evalExpr :: EvalEnv -> Expr () -> TrackTimeline
evalExpr env = \case
  ENote _ p d ->
    let dur = rawDurToRational d
        ev  = NoteEvent
          { neStart    = 0
          , neDuration = dur
          , nePitch    = pitchToMidi p + envTranspose env
          , neVelocity = envVelocity env
          }
    in TrackTimeline dur [ev]

  ERest _ d ->
    TrackTimeline (rawDurToRational d) []

  EChord _ ps d ->
    let dur = rawDurToRational d
        evs = sortEvents
          [ NoteEvent
              { neStart    = 0
              , neDuration = dur
              , nePitch    = pitchToMidi p + envTranspose env
              , neVelocity = envVelocity env
              }
          | p <- NE.toList ps
          ]
    in TrackTimeline dur evs

  ERef _ name ->
    case Map.lookup name (envPatterns env) of
      Nothing   -> TrackTimeline 0 []
      Just body -> evalExpr env body

  ESeq _ xs ->
    evalSeq env xs

  EPar _ branches ->
    let branchTls = map (evalSeq env) (NE.toList branches)
        totalDur  = maximum (0 : map tlDuration branchTls)
        allEvs    = sortEvents (concatMap tlEvents branchTls)
    in TrackTimeline totalDur allEvs

  ERepeat _ n body ->
    let iters = [1 .. n]
        tls   = [evalExpr (env { envIter = i }) body | i <- iters]
    in concatTimelines tls

  ETranspose _ k body ->
    evalExpr (env { envTranspose = envTranspose env + k }) body

  EReverse _ body ->
    let TrackTimeline dur evs = evalExpr env body
        revEv e = e { neStart = dur - (neStart e + neDur e) }
    in TrackTimeline dur (sortEvents (map revEv evs))

  EEvery _ period tr body ->
    if period > 0 && envIter env `mod` period == 0
      then case tr of
        TrTranspose k -> evalExpr (env { envTranspose = envTranspose env + k }) body
        TrReverse     -> evalExpr env (EReverse () body)
      else evalExpr env body

  EVelocity _ v body ->
    evalExpr (env { envVelocity = v }) body

  where
    neDur = neDuration

evalSeq :: EvalEnv -> [Expr ()] -> TrackTimeline
evalSeq env = concatTimelines . map (evalExpr env)

concatTimelines :: [TrackTimeline] -> TrackTimeline
concatTimelines = finish . foldl step (0, [])
  where
    step (offset, acc) (TrackTimeline dur evs) =
      let shifted = map (\e -> e { neStart = neStart e + offset }) evs
      in (offset + dur, shifted : acc)
    finish (totalDur, revChunks) =
      TrackTimeline totalDur (sortEvents (concat (reverse revChunks)))

sortEvents :: [NoteEvent] -> [NoteEvent]
sortEvents = sortBy (comparing (\e -> (neStart e, nePitch e, neDuration e, neVelocity e)))

rawDurToRational :: RawDur -> Rational
rawDurToRational (RawDur n d)
  | d == 0    = 0
  | otherwise = n % d

-- | Pure AST transpose transform. Satisfies @transposeExpr 0 == id@.
transposeExpr :: Int -> Expr ann -> Expr ann
transposeExpr 0 e = e
transposeExpr k e = case e of
  ENote a p d        -> ENote a (transposePitch k p) d
  ERest a d          -> ERest a d
  EChord a ps d      -> EChord a (fmap (transposePitch k) ps) d
  ERef a name        -> ETranspose a k (ERef a name)
  ESeq a xs          -> ESeq a (map (transposeExpr k) xs)
  EPar a branches    -> EPar a (fmap (map (transposeExpr k)) branches)
  ERepeat a n body   -> ERepeat a n (transposeExpr k body)
  ETranspose a m b   -> ETranspose a m (transposeExpr k b)
  EReverse a body    -> EReverse a (transposeExpr k body)
  EEvery a n tr body -> EEvery a n tr (transposeExpr k body)
  EVelocity a v body -> EVelocity a v (transposeExpr k body)

-- | Pure structural AST reverse transform. Satisfies @reverseExpr . reverseExpr == id@.
reverseExpr :: Expr ann -> Expr ann
reverseExpr = \case
  ENote a p d        -> ENote a p d
  ERest a d          -> ERest a d
  EChord a ps d      -> EChord a ps d
  ERef a name        -> ERef a name
  ESeq a xs          -> ESeq a (reverse (map reverseExpr xs))
  EPar a branches    -> EPar a (fmap (reverse . map reverseExpr) branches)
  ERepeat a n body   -> ERepeat a n (reverseExpr body)
  ETranspose a k b   -> ETranspose a k (reverseExpr b)
  EReverse a body    -> EReverse a (reverseExpr body)
  EEvery a n tr body -> EEvery a n tr (reverseExpr body)
  EVelocity a v body -> EVelocity a v (reverseExpr body)

-- | Compute the exact rational duration (in whole notes) of an AST expression.
exprDuration :: Map Text (Expr ann) -> Expr ann -> Rational
exprDuration pats = go
  where
    go = \case
      ENote _ _ d      -> rawDurToRational d
      ERest _ d        -> rawDurToRational d
      EChord _ _ d     -> rawDurToRational d
      ERef _ name      -> maybe 0 go (Map.lookup name pats)
      ESeq _ xs        -> sum (map go xs)
      EPar _ branches  -> maximum (0 : map (sum . map go) (NE.toList branches))
      ERepeat _ n body -> fromIntegral (max 0 n) * go body
      ETranspose _ _ b -> go b
      EReverse _ b     -> go b
      EEvery _ _ _ b   -> go b
      EVelocity _ _ b  -> go b

-- | Render evaluated events in a deterministic tabular text format.
formatEventsText :: ScoreEvents -> Text
formatEventsText ScoreEvents{..} =
  T.unlines $
    ("tempo: " <> T.pack (show seTempo) <> " bpm")
      : concatMap formatTrack seTracks
  where
    formatTrack TrackEvents{..} =
      let progStr = maybe "none" (T.pack . show) teProgram
          hdr =
            "track " <> prettyStringLit teName
              <> " (channel " <> T.pack (show teChannel)
              <> ", program " <> progStr
              <> ", duration " <> fmtRat teDuration
              <> ", events " <> T.pack (show (length teEvents))
              <> "):"
          evLines = map formatEvent teEvents
      in hdr : evLines

    formatEvent NoteEvent{..} =
      "  "
        <> padRight 10 (fmtRat neStart)
        <> "dur=" <> padRight 8 (fmtRat neDuration)
        <> "pitch=" <> padRight 5 (prettyPitch (midiToPitch nePitch))
        <> "(" <> padLeft 3 (T.pack (show nePitch)) <> ")  "
        <> "vel=" <> T.pack (show neVelocity)

    fmtRat r = T.pack (show (numerator r)) <> "/" <> T.pack (show (denominator r))

    padRight n s = s <> T.replicate (max 0 (n - T.length s)) " "
    padLeft  n s = T.replicate (max 0 (n - T.length s)) " " <> s
